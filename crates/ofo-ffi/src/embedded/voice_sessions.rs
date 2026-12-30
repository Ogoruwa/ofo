//! Push-to-talk voice session lifecycle and scoped ephemeral preview streams.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use anyhow::{Result, anyhow, bail};

use crate::api::{VoicePreviewDto, VoicePublicEventDto, VoiceSessionDto};
use crate::embedded::EmbeddedNode;
use crate::embedded::node::{PreviewSubscription, PublicSubscription};
use crate::embedded::util::{voice_preview_dto, voice_public_event_dto};
use crate::frb_generated::StreamSink;

const MIN_TIER2_CONFIDENCE: f32 = 0.85;

impl EmbeddedNode {
    /// Pauses or resumes listening (warm standby). Never cancels an active capture.
    /// Returns the resulting `paused` state.
    pub async fn voice_set_paused(&self, paused: bool) -> Result<bool> {
        let mut vc = self.voice.lock().await;
        vc.set_paused(paused).map_err(|e| anyhow!("{e}"))?;
        // An explicit user pause/resume owns `kws_paused` — clear any in-flight capture flag so
        // `resume_kws_after_capture()` never overrides the user's explicit pause when capture ends.
        self.kws_paused_by_capture.store(false, Ordering::SeqCst);
        self.kws_paused.store(paused, Ordering::SeqCst);
        Ok(paused)
    }

    /// Resumes the background KWS listener if it was paused specifically for an active capture
    /// (and never overrides an explicit user-requested warm standby pause).
    pub(crate) fn resume_kws_after_capture(&self) {
        if self.kws_paused_by_capture.swap(false, Ordering::SeqCst) {
            self.kws_paused.store(false, Ordering::SeqCst);
        }
    }

    /// Starts or stops the opt-in background wake-word (KWS) listener using the
    /// configured local voice pack. Returns the resulting `enabled` state.
    pub async fn voice_set_wake_word(
        self: &Arc<Self>,
        enabled: bool,
        wake_phrase: &str,
    ) -> Result<bool> {
        #[cfg(feature = "voice-sherpa")]
        {
            if !enabled {
                self.kws_enabled.store(false, Ordering::SeqCst);
                let to_stop = self
                    .kws_listener
                    .lock()
                    .ok()
                    .and_then(|mut slot| slot.take());
                if let Some(handle) = to_stop {
                    let _ = tokio::task::spawn_blocking(move || handle.stop()).await;
                }
                return Ok(false);
            }
            let models_root = self
                .voice_models_root
                .lock()
                .ok()
                .and_then(|g| g.clone())
                .ok_or_else(|| anyhow!("Voice models are not configured on this node."))?;
            let phrase = if wake_phrase.trim().is_empty() {
                ofo_voice::DEFAULT_WAKE_PHRASE
            } else {
                wake_phrase.trim()
            };
            let rt_handle = tokio::runtime::Handle::try_current()
                .map_err(|e| anyhow!("No active Tokio runtime for wake-word listener: {e}"))?;
            let weak_node = Arc::downgrade(self);
            let models_root_owned = models_root;
            let phrase_owned = phrase.to_owned();
            let kws_enabled = Arc::clone(&self.kws_enabled);
            let kws_paused = Arc::clone(&self.kws_paused);
            kws_enabled.store(true, Ordering::SeqCst);
            let start_res = tokio::task::spawn_blocking(move || {
                crate::voice::start_stt_kws_listener(
                    &models_root_owned,
                    &phrase_owned,
                    kws_enabled,
                    kws_paused,
                    10,
                    move |stt_tail| {
                        let Some(node) = weak_node.upgrade() else {
                            let mut doomed = stt_tail;
                            ofo_voice::wipe_frames(&mut doomed);
                            return;
                        };
                        rt_handle.spawn(async move {
                            let target_surface = node
                                .preview_subs
                                .lock()
                                .ok()
                                .and_then(|subs| subs.keys().next().cloned())
                                .unwrap_or_else(|| "wake_word".to_owned());
                            // Open capture FIRST so the listen-start cue plays only once the
                            // microphone stream is actually active (never before/on failure).
                            if node
                                .start_capture_internal(
                                    &target_surface,
                                    ofo_voice::TriggerSource::WakeWord,
                                    stt_tail,
                                )
                                .await
                                .is_ok()
                            {
                                node.voice.lock().await.emit_wake_detected();
                            }
                        });
                    },
                )
            })
            .await
            .map_err(|e| anyhow!("Wake-word listener spawn failed: {e}"));
            let handle = match start_res {
                Ok(Ok(h)) => h,
                Ok(Err(err)) => {
                    self.kws_enabled.store(false, Ordering::SeqCst);
                    return Err(err);
                }
                Err(err) => {
                    self.kws_enabled.store(false, Ordering::SeqCst);
                    return Err(err);
                }
            };
            let old = self
                .kws_listener
                .lock()
                .ok()
                .and_then(|mut slot| slot.replace(handle));
            if let Some(old_handle) = old {
                let _ = tokio::task::spawn_blocking(move || old_handle.stop()).await;
            }
            Ok(true)
        }
        #[cfg(not(feature = "voice-sherpa"))]
        {
            let _ = (enabled, wake_phrase);
            Ok(false)
        }
    }

    pub async fn voice_start(&self, surface_id: &str) -> Result<VoiceSessionDto> {
        self.start_capture_internal(surface_id, ofo_voice::TriggerSource::PushToTalk, Vec::new())
            .await
    }

    async fn start_capture_internal(
        &self,
        surface_id: &str,
        trigger: ofo_voice::TriggerSource,
        mut pre_roll_stt_tail: Vec<ofo_voice::AudioFrame>,
    ) -> Result<VoiceSessionDto> {
        let surface = if surface_id.trim().is_empty() {
            "default"
        } else {
            surface_id.trim()
        };
        let hooks = self
            .voice_hooks
            .lock()
            .map(|h| h.clone())
            .unwrap_or_default();
        // If the user taps Speak (PushToTalk) during an active WakeWord capture, explicitly
        // cancel and wipe the in-flight WakeWord session first. Never upgrade wake-word audio
        // to PushToTalk trust.
        if trigger == ofo_voice::TriggerSource::PushToTalk {
            let active_wake_owner = { self.voice.lock().await.active_wake_word_owner() };
            if let Some(old_conn) = active_wake_owner {
                if let Some(capture) = &hooks.capture {
                    capture.stop(old_conn);
                }
                let _ = self.voice.lock().await.cancel_capture(old_conn);
            }
        }
        {
            let mut vc = self.voice.lock().await;
            if let Err(err) = vc.check_can_start() {
                ofo_voice::wipe_frames(&mut pre_roll_stt_tail);
                return Err(anyhow!("{err}"));
            }
        }
        let Some(capture) = hooks.capture else {
            ofo_voice::wipe_frames(&mut pre_roll_stt_tail);
            return Err(anyhow!(
                "Microphone capture is not configured on this node."
            ));
        };
        let conn_id = self.voice_conn_for_surface(surface);
        // Pause the KWS thread (it drops its `cpal::Stream` within ~40 ms while keeping
        // models loaded in RAM) so manual capture gets exclusive mic access without
        // permanently killing wake-word listening or forcing a model reload on stop.
        let kws_was_active =
            self.kws_enabled.load(Ordering::SeqCst) && !self.kws_paused.load(Ordering::SeqCst);
        if kws_was_active {
            self.kws_paused_by_capture.store(true, Ordering::SeqCst);
            self.kws_paused.store(true, Ordering::SeqCst);
            // Wait until the KWS thread has actually dropped its `cpal::Stream` (bounded so a
            // stuck audio backend can never hang capture start).
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
            while std::time::Instant::now() < deadline {
                let still_open = {
                    #[cfg(feature = "voice-sherpa")]
                    {
                        self.kws_listener
                            .lock()
                            .ok()
                            .and_then(|g| g.as_ref().map(|h| h.is_stream_open()))
                            .unwrap_or(false)
                    }
                    #[cfg(not(feature = "voice-sherpa"))]
                    {
                        false
                    }
                };
                if !still_open {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        }
        // Start the VoiceController session & push pre-roll BEFORE opening the mic
        // so early audio frames never hit `push_audio_frame` without an active session.
        let start_res = {
            let mut vc = self.voice.lock().await;
            let res = vc.start_capture_with_trigger(conn_id, surface, trigger);
            if res.is_ok() {
                for frame in pre_roll_stt_tail.drain(..) {
                    if vc.push_audio_frame(conn_id, frame).is_err() {
                        break;
                    }
                }
            }
            res
        };
        ofo_voice::wipe_frames(&mut pre_roll_stt_tail);
        if let Err(err) = start_res {
            self.resume_kws_after_capture();
            return Err(anyhow!("{err}"));
        }
        if let Err(err) = capture.start(conn_id, Arc::clone(&self.voice)) {
            let _ = self.voice.lock().await.cancel_capture(conn_id);
            self.resume_kws_after_capture();
            return Err(anyhow!(err));
        }
        if let Ok(mut active) = self.active_voice_surface.lock() {
            *active = Some(surface.to_owned());
        }
        Ok(VoiceSessionDto {
            surface_id: surface.to_owned(),
            mic_active: true,
            processing: false,
        })
    }

    pub async fn voice_stop(&self) -> Result<VoiceSessionDto> {
        let surface = self
            .active_voice_surface
            .lock()
            .ok()
            .and_then(|mut g| g.take());
        let Some(surface) = surface else {
            bail!("No active microphone capture.");
        };
        let conn_id = self.voice_conn_for_surface(&surface);
        let hooks = self
            .voice_hooks
            .lock()
            .map(|h| h.clone())
            .unwrap_or_default();
        if let Some(capture) = hooks.capture.clone() {
            let _ = tokio::task::spawn_blocking(move || capture.stop(conn_id)).await;
        }
        self.resume_kws_after_capture();
        let drained = {
            let mut vc = self.voice.lock().await;
            vc.take_for_processing(conn_id)
                .map_err(|e| anyhow!("{e}"))?
        };
        if let Some(processor) = hooks.processor {
            processor.spawn_stop(drained, Arc::clone(&self.voice));
            Ok(VoiceSessionDto {
                surface_id: surface,
                mic_active: false,
                processing: true,
            })
        } else {
            let directory = self.build_directory();
            let mut vc = self.voice.lock().await;
            let mut sessions = self
                .sessions
                .lock()
                .map_err(|_| anyhow!("Session manager mutex poisoned."))?;
            let mut drained = drained;
            let _ = vc.finish_processing(
                &mut drained,
                None,
                &self.intent_pipeline,
                &mut sessions,
                &directory,
                MIN_TIER2_CONFIDENCE,
                |_| {},
            );
            Ok(VoiceSessionDto {
                surface_id: surface,
                mic_active: false,
                processing: false,
            })
        }
    }

    pub async fn voice_cancel(&self) -> Result<VoiceSessionDto> {
        let surface = self
            .active_voice_surface
            .lock()
            .ok()
            .and_then(|mut g| g.take())
            .unwrap_or_else(|| "default".to_owned());
        let conn_id = self.voice_conn_for_surface(&surface);
        let hooks = self
            .voice_hooks
            .lock()
            .map(|h| h.clone())
            .unwrap_or_default();
        if let Some(capture) = hooks.capture.clone() {
            let _ = tokio::task::spawn_blocking(move || capture.stop(conn_id)).await;
        }
        self.resume_kws_after_capture();
        {
            let mut vc = self.voice.lock().await;
            vc.cancel_capture(conn_id).map_err(|e| anyhow!("{e}"))?;
        }
        Ok(VoiceSessionDto {
            surface_id: surface,
            mic_active: false,
            processing: false,
        })
    }

    pub async fn voice_subscribe_public(
        &self,
        sink: StreamSink<VoicePublicEventDto>,
    ) -> Result<()> {
        let mut rx = {
            let vc = self.voice.lock().await;
            vc.subscribe_public()
        };
        if let Ok(mut slot) = self.public_sub.lock()
            && let Some(old) = slot.take()
        {
            old.task.abort();
        }
        let task = tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(ev) => {
                        if sink.add(voice_public_event_dto(ev)).is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
        if let Ok(mut slot) = self.public_sub.lock() {
            *slot = Some(PublicSubscription { task });
        }
        Ok(())
    }

    pub async fn voice_subscribe_preview(
        &self,
        surface_id: &str,
        sink: StreamSink<VoicePreviewDto>,
    ) -> Result<()> {
        let surface = if surface_id.trim().is_empty() {
            "default"
        } else {
            surface_id.trim()
        }
        .to_owned();
        let generation = self.next_generation.fetch_add(1, Ordering::SeqCst);
        let conn_id = self.voice_conn_for_surface(&surface);
        let mut rx = {
            let mut vc = self.voice.lock().await;
            vc.unregister_session(conn_id);
            vc.register_session(conn_id)
        };
        if let Ok(mut subs) = self.preview_subs.lock()
            && let Some(old) = subs.remove(&surface)
        {
            old.task.abort();
        }
        let previews = Arc::clone(&self.preview_subs);
        let surface_task = surface.clone();
        let task = tokio::spawn(async move {
            while let Some(preview) = rx.recv().await {
                if sink.add(voice_preview_dto(preview)).is_err() {
                    break;
                }
            }
            if let Ok(mut subs) = previews.lock()
                && let Some(existing) = subs.get(&surface_task)
                && existing.generation == generation
            {
                subs.remove(&surface_task);
            }
        });
        if let Ok(mut subs) = self.preview_subs.lock() {
            subs.insert(
                surface,
                PreviewSubscription {
                    conn_id,
                    generation,
                    task,
                },
            );
        }
        Ok(())
    }

    pub async fn voice_unsubscribe_preview(&self, surface_id: &str) -> Result<()> {
        let surface = if surface_id.trim().is_empty() {
            "default"
        } else {
            surface_id.trim()
        };
        let removed = self
            .preview_subs
            .lock()
            .ok()
            .and_then(|mut subs| subs.remove(surface));
        if let Some(sub) = removed {
            sub.task.abort();
            let mut vc = self.voice.lock().await;
            vc.unregister_session(sub.conn_id);
        }
        Ok(())
    }

    #[allow(dead_code)]
    pub(crate) fn voice_preview_is_subscribed(&self, surface_id: &str) -> bool {
        self.preview_subs
            .lock()
            .map(|s| s.contains_key(surface_id))
            .unwrap_or(false)
    }
}
