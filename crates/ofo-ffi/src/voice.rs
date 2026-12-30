//! In-process microphone capture (`cpal` 0.18.2) and `sherpa-onnx` STT runner for `ofo-ffi`.
//!
//! The raw audio path stays strictly inside Rust: `cpal` callback → lock-free `rtrb` ring
//! (`ZeroedSample`) → resampled `AudioFrame` → `VoiceController` (`Zeroizing` Ofo-owned buffers).
//! Audio never crosses FFI and is never persisted. Internal native `sherpa-onnx` copies are
//! outside Rust's control.

use std::sync::Arc;

use libofo_node::{VoiceCaptureHook, VoiceStopProcessor};

#[derive(Clone, Default)]
pub struct VoiceHooks {
    pub capture: Option<Arc<dyn VoiceCaptureHook>>,
    pub processor: Option<Arc<dyn VoiceStopProcessor>>,
}

#[cfg(feature = "voice-sherpa")]
pub(crate) use ofo_voice::cpal_host::KwsListenerHandle;
#[cfg(feature = "voice-sherpa")]
pub(crate) use sherpa_backend::{configure_sherpa_voice_hooks, start_stt_kws_listener};

#[cfg(feature = "voice-sherpa")]
mod sherpa_backend {
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, Weak, mpsc};
    use std::thread::{self, JoinHandle};
    use std::time::Duration;

    use anyhow::{Result, anyhow};
    use libofo_node::{DrainedCapture, VoiceCaptureHook, VoiceController, VoiceStopProcessor};
    use ofo_controller::PipelineOutcome;
    use ofo_proto::pb;
    use ofo_voice::cpal_host::{self, KwsListenerHandle};
    use ofo_voice::{
        AudioFrame, EndOfSpeechTracker, ExecutionProvider, HypothesisGateDecision, SherpaSileroVad,
        SherpaStreamingStt, SpeakerGateDecision, SpeakerMatchOutcome, StreamingStt,
        UtteranceResult, VAD_MODEL_ID, VerifiedVoicePack, VoicePackFeatures, VoiceTimingTelemetry,
        compile_hotwords,
    };

    use super::VoiceHooks;
    use crate::embedded::EmbeddedNode;

    const MIN_TIER2_CONFIDENCE: f32 = 0.85;

    struct RunningMic {
        conn_id: u64,
        stop_flag: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    impl RunningMic {
        fn shutdown(mut self) {
            self.stop_flag.store(true, Ordering::SeqCst);
            if let Some(handle) = self.thread.take() {
                let _ = handle.join();
            }
        }
    }

    /// Host microphone capture backed by `cpal`; audio never crosses the FFI boundary.
    #[derive(Default)]
    pub struct CpalMicCapture {
        running: Mutex<Option<RunningMic>>,
        auto_stop_node: Option<Weak<EmbeddedNode>>,
        auto_stop_vad: Option<Arc<Mutex<SherpaSileroVad>>>,
        auto_stop_processor: Option<Arc<dyn VoiceStopProcessor>>,
    }

    impl CpalMicCapture {
        pub fn new() -> Self {
            Self::default()
        }

        pub fn with_auto_stop(
            mut self,
            node: Weak<EmbeddedNode>,
            vad: Option<Arc<Mutex<SherpaSileroVad>>>,
            processor: Arc<dyn VoiceStopProcessor>,
        ) -> Self {
            self.auto_stop_node = Some(node);
            self.auto_stop_vad = vad;
            self.auto_stop_processor = Some(processor);
            self
        }
    }

    impl VoiceCaptureHook for CpalMicCapture {
        fn start(
            &self,
            conn_id: u64,
            voice: Arc<tokio::sync::Mutex<VoiceController>>,
        ) -> std::result::Result<(), String> {
            let mut guard = self
                .running
                .lock()
                .map_err(|_| "microphone state mutex poisoned".to_owned())?;
            if guard
                .as_ref()
                .is_some_and(|m| m.stop_flag.load(Ordering::SeqCst))
                && let Some(finished) = guard.take()
            {
                finished.shutdown();
            }
            if guard.is_some() {
                return Err("microphone capture is already active".to_owned());
            }

            let stop_flag = Arc::new(AtomicBool::new(false));
            let stop_for_thread = Arc::clone(&stop_flag);
            let node = self.auto_stop_node.clone();
            let vad = self.auto_stop_vad.clone();
            let processor = self.auto_stop_processor.clone();
            let (init_tx, init_rx) = mpsc::sync_channel::<Result<(), String>>(1);

            let handle = thread::Builder::new()
                .name("ofo-ffi-mic".to_owned())
                .spawn(move || {
                    run_cpal_capture_thread(
                        conn_id,
                        voice,
                        stop_for_thread,
                        init_tx,
                        node,
                        vad,
                        processor,
                    );
                })
                .map_err(|e| format!("failed to spawn microphone capture thread: {e}"))?;

            match init_rx.recv_timeout(Duration::from_secs(5)) {
                Ok(Ok(())) => {
                    *guard = Some(RunningMic {
                        conn_id,
                        stop_flag,
                        thread: Some(handle),
                    });
                    Ok(())
                }
                Ok(Err(err)) => {
                    stop_flag.store(true, Ordering::SeqCst);
                    let _ = handle.join();
                    Err(err)
                }
                Err(_) => {
                    stop_flag.store(true, Ordering::SeqCst);
                    let _ = handle.join();
                    Err("timed out opening default microphone".to_owned())
                }
            }
        }

        fn stop(&self, conn_id: u64) {
            let to_stop = self.running.lock().ok().and_then(|mut g| {
                if g.as_ref().is_some_and(|m| m.conn_id == conn_id) {
                    g.take()
                } else {
                    None
                }
            });
            if let Some(mic) = to_stop {
                mic.shutdown();
            }
        }
    }

    fn run_cpal_capture_thread(
        conn_id: u64,
        voice: Arc<tokio::sync::Mutex<VoiceController>>,
        stop_flag: Arc<AtomicBool>,
        init_tx: mpsc::SyncSender<Result<(), String>>,
        node: Option<Weak<EmbeddedNode>>,
        vad: Option<Arc<Mutex<SherpaSileroVad>>>,
        processor: Option<Arc<dyn VoiceStopProcessor>>,
    ) {
        if let Some(v) = &vad
            && let Ok(mut g) = v.lock()
        {
            g.reset();
        }
        let mut eos = EndOfSpeechTracker::with_default_silence();
        let mut auto_stop_drained = None;

        cpal_host::run_ring_capture_loop(true, &stop_flag, &init_tx, |frame| {
            let sample_count = frame.samples().len();
            let should_auto_stop = if let (Some(v), Some(_)) = (&vad, &processor) {
                v.lock()
                    .ok()
                    .map(|mut g| g.poll_speech(&frame))
                    .is_some_and(|(speaking_now, segment_finished)| {
                        if segment_finished {
                            eos.mark_saw_speech();
                        }
                        eos.observe(speaking_now, sample_count)
                    })
            } else {
                false
            };
            let mut vc = voice.blocking_lock();
            if vc.push_audio_frame(conn_id, frame).is_err() {
                stop_flag.store(true, Ordering::SeqCst);
                return false;
            }
            if should_auto_stop {
                if let Ok(drained) = vc.take_for_processing(conn_id) {
                    auto_stop_drained = Some(drained);
                }
                stop_flag.store(true, Ordering::SeqCst);
                return false;
            }
            true
        });

        if let Some(v) = &vad
            && let Ok(mut g) = v.lock()
        {
            g.reset();
        }
        if let Some(node_ref) = node.and_then(|w| w.upgrade()) {
            // `cpal::Stream` is already dropped by `run_ring_capture_loop`, so it is safe to
            // hand the microphone back to the KWS listener even after VAD auto-stop or error.
            if auto_stop_drained.is_some()
                && let Ok(mut active) = node_ref.active_voice_surface.lock()
            {
                *active = None;
            }
            node_ref.resume_kws_after_capture();
        }
        if let (Some(drained), Some(proc_ref)) = (auto_stop_drained, processor) {
            proc_ref.spawn_stop(drained, Arc::clone(&voice));
        }
    }

    /// Runs verified `sherpa-onnx` streaming STT after `voice.stop` and routes transcripts through
    /// the embedded intent pipeline, shared per-surface sessions, and Target Command path.
    pub struct FfiVoiceStopProcessor {
        node: Weak<EmbeddedNode>,
        stt: Arc<Mutex<SherpaStreamingStt>>,
        vad: Option<Arc<Mutex<SherpaSileroVad>>>,
        rt_handle: tokio::runtime::Handle,
    }

    impl VoiceStopProcessor for FfiVoiceStopProcessor {
        fn spawn_stop(
            &self,
            mut drained: DrainedCapture,
            voice: Arc<tokio::sync::Mutex<VoiceController>>,
        ) {
            let stt = Arc::clone(&self.stt);
            let vad = self.vad.clone();
            let node_weak = self.node.clone();

            self.rt_handle.spawn(async move {
                let buffers_result = tokio::task::spawn_blocking(move || {
                    let mut vad_ms = 0u64;
                    if let Some(vad_arc) = &vad {
                        let vad_start = std::time::Instant::now();
                        let has_speech = match vad_arc.lock() {
                            Ok(mut guard) => guard.has_speech_in_utterance(&drained.buffers),
                            Err(_) => true,
                        };
                        vad_ms = vad_start.elapsed().as_millis() as u64;
                        if !has_speech {
                            drained.wipe();
                            return (drained, Ok(Vec::new()), vad_ms, 0u64);
                        }
                    }
                    let stt_start = std::time::Instant::now();
                    let res = match stt.lock() {
                        Ok(mut guard) => guard
                            .transcribe(&drained.buffers)
                            .map_err(|e| e.to_string()),
                        Err(_) => Err("STT mutex poisoned".to_owned()),
                    };
                    drained.wipe();
                    (drained, res, vad_ms, stt_start.elapsed().as_millis() as u64)
                })
                .await;

                let Ok((mut drained, transcribe_res, vad_ms, stt_ms)) = buffers_result else {
                    return;
                };

                let utterance = match transcribe_res {
                    Ok(hypotheses) if !hypotheses.is_empty() => Some(UtteranceResult {
                        hypotheses,
                        speaker_match: SpeakerMatchOutcome::NotEnrolled,
                        trigger_source: drained.trigger,
                        timing: VoiceTimingTelemetry {
                            vad_ms,
                            stt_ms,
                            noise_rtt_ms: None,
                            exec_ms: None,
                        },
                    }),
                    Ok(_) => {
                        eprintln!(
                            "ofo-voice: stt returned no hypotheses (vad_ms={vad_ms}, stt_ms={stt_ms})"
                        );
                        None
                    }
                    Err(ref err) => {
                        let code = if err == "STT mutex poisoned" {
                            "stt_mutex_poisoned"
                        } else {
                            "stt_transcribe_failed"
                        };
                        eprintln!(
                            "ofo-voice: stt failed (code={code}, vad_ms={vad_ms}, stt_ms={stt_ms})"
                        );
                        None
                    }
                };

                let Some(node) = node_weak.upgrade() else {
                    drained.wipe();
                    return;
                };

                let utterance_text = utterance
                    .as_ref()
                    .and_then(|u| u.hypotheses.first().map(|h| h.text.clone()));
                let (stop_res, pending_resolved, pending_cancel, confirmation, cleared_challenge) = {
                    let mut vc = voice.lock().await;
                    let mut sessions = match node.sessions.lock() {
                        Ok(g) => g,
                        Err(_) => return,
                    };
                    let directory = node.build_directory();
                    let mut resolved_cmd = None;
                    let mut cancel_req = false;
                    let mut confirmation = None;
                    let mut cleared_challenge = None;
                    let res = vc.finish_processing(
                        &mut drained,
                        utterance,
                        &node.intent_pipeline,
                        &mut sessions,
                        &directory,
                        MIN_TIER2_CONFIDENCE,
                        |output| match &output.outcome {
                            PipelineOutcome::Ready(resolved) => {
                                resolved_cmd = Some(resolved.clone());
                            }
                            PipelineOutcome::NeedsConfirmation { challenge_id, .. } => {
                                confirmation = Some(*challenge_id);
                            }
                            PipelineOutcome::ConfirmationDecision {
                                challenge_id,
                                approved,
                                capability,
                                args,
                                target,
                            } => {
                                cleared_challenge = Some(*challenge_id);
                                if *approved {
                                    resolved_cmd = Some(crate::embedded::resolved_from(
                                        *capability,
                                        args.clone(),
                                        target.clone(),
                                    ));
                                }
                            }
                            PipelineOutcome::Cancel { .. } => {
                                cancel_req = true;
                            }
                            _ => {}
                        },
                    );
                    (
                        res,
                        resolved_cmd,
                        cancel_req,
                        confirmation,
                        cleared_challenge,
                    )
                };

                if let Some(challenge_id) = cleared_challenge
                    && let Ok(mut map) = node.surface_by_challenge.lock()
                {
                    map.remove(&challenge_id);
                }

                if let Some(challenge_id) = confirmation {
                    node.register_controller_challenge(challenge_id, &drained.surface_id);
                }

                if stop_res.cancelled {
                    return;
                }
                if pending_cancel {
                    node.cancel_surface(&drained.surface_id).await;
                    return;
                }
                if stop_res.hypothesis_gate == Some(HypothesisGateDecision::Pass)
                    && stop_res.speaker_gate == Some(SpeakerGateDecision::Allow)
                    && let Some(mut resolved) = pending_resolved
                {
                    resolved.target = node.apply_active_target(
                        utterance_text.as_deref(),
                        resolved.target,
                        resolved.capability,
                    );
                    let target_label = match &resolved.target {
                        ofo_controller::TargetRef::Node(n) if n.node_id == node.self_id() => {
                            "local".to_owned()
                        }
                        other => other.display_label().to_owned(),
                    };
                    let (message, challenge_id, otp_required, tier) = match node
                        .dispatch_resolved(&drained.surface_id, &resolved, pb::Origin::Voice)
                        .await
                    {
                        Ok(out) if out.fresh_unlock_required => (
                            format!(
                                "Target: {target_label}\n{} Not sent. Unlock, then say it again.",
                                out.message
                            ),
                            out.challenge_id,
                            out.otp_required,
                            out.tier,
                        ),
                        Ok(out) => (
                            format!(
                                "Target: {target_label}\n{}",
                                out.prompt.unwrap_or(out.message)
                            ),
                            out.challenge_id,
                            out.otp_required,
                            out.tier,
                        ),
                        Err(err) => {
                            eprintln!(
                                "ofo-voice: dispatch failed (capability={}, tier={})",
                                resolved.capability.as_str(),
                                resolved.tier.as_u8()
                            );
                            (
                                format!("Target: {target_label}\nNot sent: {err}"),
                                None,
                                false,
                                None,
                            )
                        }
                    };
                    let heard_text = stop_res
                        .utterance
                        .as_ref()
                        .and_then(|u| u.hypotheses.first())
                        .map(|h| h.text.clone())
                        .unwrap_or_default();
                    voice.lock().await.publish_outcome(
                        drained.owner_conn_id,
                        libofo_node::HeardDispatchedPreview {
                            surface_id: drained.surface_id.clone(),
                            heard_text,
                            dispatched_message: message,
                            confidence: None,
                            hypothesis_gate: stop_res.hypothesis_gate,
                            speaker_gate: stop_res.speaker_gate,
                            challenge_id,
                            otp_required,
                            tier: tier.and_then(|t| u8::try_from(t).ok()),
                        },
                    );
                } else {
                    eprintln!(
                        "ofo-voice: command not dispatched (hypothesis_gate={:?}, speaker_gate={:?}, has_resolved={})",
                        stop_res.hypothesis_gate,
                        stop_res.speaker_gate,
                        pending_resolved.is_some()
                    );
                }
            });
        }
    }

    /// Verifies the local voice pack and installs `cpal` capture + sherpa STT hooks.
    pub fn configure_sherpa_voice_hooks(
        node: &Arc<EmbeddedNode>,
        models_root: &Path,
    ) -> Result<()> {
        let enable_vad = models_root.join(VAD_MODEL_ID).is_dir();
        let voice_num_threads = node.node.settings().voice_num_threads as usize;
        let pack = VerifiedVoicePack::load_with_threads(
            models_root,
            true,
            ExecutionProvider::CpuXnnpack,
            VoicePackFeatures {
                enable_kws: false,
                enable_speaker_verification: false,
                enable_vad,
            },
            voice_num_threads,
        )
        .map_err(|e| {
            anyhow!(
                "failed to verify voice models at {}: {e}",
                models_root.display()
            )
        })?;

        let vad = match &pack.vad {
            Some(vad_cfg) => Some(Arc::new(Mutex::new(
                SherpaSileroVad::from_verified(true, vad_cfg)
                    .map_err(|e| anyhow!("failed to initialize Silero VAD: {e}"))?,
            ))),
            None => None,
        };

        let mut phrases: Vec<String> = Vec::new();
        for cap in ofo_catalog::BUILTIN_CAPABILITIES {
            for tmpl in cap.utterance_templates {
                if !tmpl.contains('{') {
                    phrases.push((*tmpl).to_owned());
                }
            }
        }
        phrases.push(node.node.identity().display_id().to_owned());
        if let Some(cdb) = node.node.controller_db() {
            if let Ok(peers) = cdb.list_peers(false) {
                for peer in peers {
                    if !peer.name.trim().is_empty() {
                        phrases.push(peer.name);
                    }
                }
            }
            if let Ok(aliases) = cdb.list_aliases() {
                for alias in aliases {
                    if !alias.alias.trim().is_empty() {
                        phrases.push(alias.alias);
                    }
                }
            }
        }
        let phrase_refs: Vec<&str> = phrases.iter().map(String::as_str).collect();
        let hotwords = compile_hotwords(&phrase_refs, pack.stt.hotwords_score);
        let stt = SherpaStreamingStt::from_verified(true, &pack.stt, Some(hotwords))
            .map_err(|e| anyhow!("failed to initialize sherpa-onnx recognizer: {e}"))?;

        let proc_arc: Arc<dyn VoiceStopProcessor> = Arc::new(FfiVoiceStopProcessor {
            node: Arc::downgrade(node),
            stt: Arc::new(Mutex::new(stt)),
            vad: vad.clone(),
            rt_handle: tokio::runtime::Handle::current(),
        });
        node.install_voice_hooks(VoiceHooks {
            capture: Some(Arc::new(CpalMicCapture::new().with_auto_stop(
                Arc::downgrade(node),
                vad,
                Arc::clone(&proc_arc),
            ))),
            processor: Some(proc_arc),
        });
        Ok(())
    }

    /// Spawns a background `cpal` thread via `ofo_voice::cpal_host` that feeds 16 kHz mono
    /// frames into `KwsMonitor::process_frame` and invokes `on_wake(stt_tail)` outside cooldown.
    #[allow(dead_code)]
    pub fn start_stt_kws_listener(
        models_root: &Path,
        wake_phrase: &str,
        enabled: Arc<AtomicBool>,
        paused: Arc<AtomicBool>,
        cooldown_frames: usize,
        on_wake: impl Fn(Vec<AudioFrame>) + Send + 'static,
    ) -> Result<KwsListenerHandle> {
        cpal_host::start_stt_kws_listener(
            "ofo-kws-loop",
            models_root,
            wake_phrase,
            enabled,
            paused,
            cooldown_frames,
            on_wake,
        )
        .map_err(|e| anyhow!(e))
    }

    // Keep unused-import guard for `pb`/`DrainedCapture`/etc. when check builds this module.
    #[allow(dead_code)]
    fn _assert_traits() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<CpalMicCapture>();
        assert_send_sync::<FfiVoiceStopProcessor>();
    }
}

// Re-export the trait names so this module compiles cleanly when the feature is disabled.
#[allow(unused_imports)]
use libofo_node::VoiceController;
#[allow(dead_code)]
type _UnusedHooks = (
    Option<Arc<dyn VoiceCaptureHook>>,
    Option<Arc<dyn VoiceStopProcessor>>,
);
