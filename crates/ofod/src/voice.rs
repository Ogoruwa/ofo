//! Linux desktop microphone capture (`cpal` 0.18.2) and `sherpa-onnx` STT runner for `ofod`.
//!
//! Enabled strictly behind `--features voice-sherpa` and `mode.has_controller()`.
//! Raw audio stays in `Zeroizing` Ofo-owned buffers and never crosses local IPC.
//! (Internal copies inside native C/C++ libraries such as `sherpa-onnx` are outside Rust's control.)

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use libofo_node::{
    CommandContext, DrainedCapture, NodeRuntime, VoiceCaptureHook, VoiceController,
    VoiceStopProcessor,
};
use ofo_controller::{
    IntentPipeline, PeerDirectory, PipelineOutcome, ResolvedCommand, SessionManager, TargetRef,
};
use ofo_proto::{PROTOCOL_VERSION, pb};
use ofo_voice::cpal_host;
pub use ofo_voice::cpal_host::KwsListenerHandle;
use ofo_voice::{
    EndOfSpeechTracker, ExecutionProvider, HypothesisGateDecision, SherpaSileroVad,
    SherpaStreamingStt, SpeakerGateDecision, SpeakerMatchOutcome, StreamingStt, UtteranceResult,
    VAD_MODEL_ID, VerifiedVoicePack, VoicePackFeatures, VoiceTimingTelemetry, compile_hotwords,
};

/// Default minimum confidence threshold for Tier 2+ exact-match auto-pass.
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

/// Host microphone capture backed by `cpal`, keeping audio off the IPC socket.
#[derive(Default)]
pub struct CpalMicCapture {
    running: Mutex<Option<RunningMic>>,
    auto_stop_vad: Option<Arc<Mutex<SherpaSileroVad>>>,
    auto_stop_processor: Option<Arc<dyn VoiceStopProcessor>>,
}

impl CpalMicCapture {
    pub fn new() -> Self {
        Self {
            running: Mutex::new(None),
            auto_stop_vad: None,
            auto_stop_processor: None,
        }
    }

    /// Configures live Silero VAD end-of-speech auto-stop (1.8 s trailing silence after speech).
    pub fn with_auto_stop(
        mut self,
        vad: Option<Arc<Mutex<SherpaSileroVad>>>,
        processor: Arc<dyn VoiceStopProcessor>,
    ) -> Self {
        self.auto_stop_vad = vad;
        self.auto_stop_processor = Some(processor);
        self
    }

    /// Stops any active capture immediately (used by timeout watchdog and daemon shutdown).
    pub fn stop_any(&self) {
        let active = self.running.lock().ok().and_then(|mut g| g.take());
        if let Some(mic) = active {
            mic.shutdown();
        }
    }
}

impl VoiceCaptureHook for CpalMicCapture {
    fn start(
        &self,
        conn_id: u64,
        voice: Arc<tokio::sync::Mutex<VoiceController>>,
    ) -> Result<(), String> {
        let mut guard = self
            .running
            .lock()
            .map_err(|_| "microphone state mutex poisoned".to_owned())?;
        // Reclaim any capture thread that already exited (e.g. VAD auto-stop or timeout).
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
        let vad = self.auto_stop_vad.clone();
        let processor = self.auto_stop_processor.clone();
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<(), String>>(1);

        let handle = thread::Builder::new()
            .name("ofo-mic-capture".to_owned())
            .spawn(move || {
                run_cpal_capture_thread(conn_id, voice, stop_for_thread, init_tx, vad, processor);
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

    let dropped = cpal_host::run_ring_capture_loop(false, &stop_flag, &init_tx, |frame| {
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
    if let (Some(drained), Some(proc_ref)) = (auto_stop_drained, processor) {
        proc_ref.spawn_stop(drained, Arc::clone(&voice));
    }
    if dropped > 0 {
        eprintln!("ofod warning: dropped {dropped} microphone audio samples due to backpressure");
    }
}

/// Runs verified `sherpa-onnx` streaming STT on `spawn_blocking` after `voice.stop`
/// and dispatches authorized intents through the normal Target `Command` path.
pub struct SherpaVoiceStopProcessor {
    runtime: Arc<dyn NodeRuntime>,
    stt: Arc<Mutex<SherpaStreamingStt>>,
    vad: Option<Arc<Mutex<SherpaSileroVad>>>,
    intent_pipeline: Arc<IntentPipeline>,
    sessions: Arc<Mutex<SessionManager>>,
    rt_handle: tokio::runtime::Handle,
}

impl SherpaVoiceStopProcessor {
    /// Returns the optional verified Silero VAD handle so live mic capture can auto-stop on silence.
    pub fn vad(&self) -> Option<Arc<Mutex<SherpaSileroVad>>> {
        self.vad.clone()
    }

    /// Spawns a background `cpal` thread via `ofo_voice::cpal_host` feeding 16 kHz mono frames
    /// into [`KwsMonitor::process_frame`] for headless/desktop `ofod` nodes.
    #[allow(dead_code)]
    pub fn start_stt_kws_listener(
        models_root: &Path,
        wake_phrase: &str,
        enabled: Arc<AtomicBool>,
        paused: Arc<AtomicBool>,
        cooldown_frames: usize,
        on_wake: impl Fn() + Send + 'static,
    ) -> Result<KwsListenerHandle, String> {
        cpal_host::start_stt_kws_listener(
            "ofod-kws-loop",
            models_root,
            wake_phrase,
            enabled,
            paused,
            cooldown_frames,
            move |mut stt_tail| {
                ofo_voice::wipe_frames(&mut stt_tail);
                on_wake();
            },
        )
    }

    /// Loads and BLAKE3-verifies `stt-zipformer-en-2023-06-26` (and optional `silero-vad`)
    /// from `models_root` before constructing `SherpaStreamingStt` / `SherpaSileroVad`.
    pub fn load(
        models_root: &Path,
        runtime: Arc<dyn NodeRuntime>,
        _node_id: [u8; 32],
        display_name: String,
        peer_names: Vec<String>,
        voice_num_threads: usize,
    ) -> Result<Self, String> {
        let enable_vad = models_root.join(VAD_MODEL_ID).is_dir();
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
            format!(
                "failed to verify voice models at {}: {e}",
                models_root.display()
            )
        })?;

        let vad = match &pack.vad {
            Some(vad_cfg) => Some(Arc::new(Mutex::new(
                SherpaSileroVad::from_verified(true, vad_cfg)
                    .map_err(|e| format!("failed to initialize Silero VAD: {e}"))?,
            ))),
            None => None,
        };

        let mut phrases = libofo_node::voice::collect_hotword_phrases(runtime.node());
        if !display_name.trim().is_empty() && !phrases.iter().any(|p| p == &display_name) {
            phrases.push(display_name);
        }
        for name in &peer_names {
            if !name.trim().is_empty() && !phrases.iter().any(|p| p == name) {
                phrases.push(name.clone());
            }
        }
        let phrase_refs: Vec<&str> = phrases.iter().map(String::as_str).collect();
        let hotwords = compile_hotwords(&phrase_refs, pack.stt.hotwords_score);

        let stt = SherpaStreamingStt::from_verified(true, &pack.stt, Some(hotwords))
            .map_err(|e| format!("failed to initialize sherpa-onnx recognizer: {e}"))?;

        Ok(Self {
            runtime,
            stt: Arc::new(Mutex::new(stt)),
            vad,
            intent_pipeline: Arc::new(IntentPipeline::new()),
            sessions: Arc::new(Mutex::new(SessionManager::new())),
            rt_handle: tokio::runtime::Handle::current(),
        })
    }
}

fn build_voice_command_frames(resolved: &ResolvedCommand) -> Vec<(Vec<u8>, pb::Command)> {
    let targets: Vec<Vec<u8>> = match &resolved.target {
        TargetRef::Node(node) => vec![node.node_id.to_vec()],
        TargetRef::Group { members, .. } => members.iter().map(|m| m.node_id.to_vec()).collect(),
    };
    let batch_id = if targets.len() > 1 {
        let mut bid = [0u8; 16];
        let _ = getrandom::getrandom(&mut bid);
        Some(bid.to_vec())
    } else {
        None
    };
    let issued_at_unix_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0);
    let args = resolved.to_proto_args();
    targets
        .into_iter()
        .map(|target_node| {
            let mut req_id = [0u8; 16];
            let _ = getrandom::getrandom(&mut req_id);
            let cmd = pb::Command {
                meta: Some(pb::RequestMeta {
                    id: req_id.to_vec(),
                    protocol_version: u32::from(PROTOCOL_VERSION),
                    target_node: target_node.clone(),
                    freshness_token: Vec::new(),
                    user_id: String::new(),
                    auth_method: pb::AuthMethod::DeviceUnlock as i32,
                    origin: pb::Origin::Voice as i32,
                    issued_at_unix_ms,
                    dry_run: false,
                }),
                capability: resolved.capability.as_str().to_owned(),
                args: args.clone(),
                batch_id: batch_id.clone(),
            };
            (target_node, cmd)
        })
        .collect()
}

fn build_live_directory(node: &libofo_node::OfoNode) -> PeerDirectory {
    libofo_node::voice::build_peer_directory(node)
}

impl VoiceStopProcessor for SherpaVoiceStopProcessor {
    fn spawn_stop(
        &self,
        mut drained: DrainedCapture,
        voice: Arc<tokio::sync::Mutex<VoiceController>>,
    ) {
        let runtime = Arc::clone(&self.runtime);
        let stt = Arc::clone(&self.stt);
        let vad = self.vad.clone();
        let intent_pipeline = Arc::clone(&self.intent_pipeline);
        let sessions = Arc::clone(&self.sessions);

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

            let stt_failure_msg =
                libofo_node::voice::classify_stt_failure(&transcribe_res, vad_ms, stt_ms);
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
                Ok(_) | Err(_) => None,
            };

            let (stop_res, pending_resolved, pending_cancel) = {
                let mut vc = voice.lock().await;
                let mut sessions_guard = match sessions.lock() {
                    Ok(g) => g,
                    Err(_) => return,
                };
                let live_dir = build_live_directory(runtime.node());

                let mut resolved_cmd = None;
                let mut cancel_req = None;
                let res = vc.finish_processing(
                    &mut drained,
                    utterance,
                    &intent_pipeline,
                    &mut sessions_guard,
                    &live_dir,
                    MIN_TIER2_CONFIDENCE,
                    |output| match &output.outcome {
                        PipelineOutcome::Ready(resolved) => {
                            resolved_cmd = Some(resolved.clone());
                        }
                        PipelineOutcome::Cancel { .. } => {
                            cancel_req = Some(pb::Cancel {
                                what: Some(pb::cancel::What::RequestId(Vec::new())),
                            });
                        }
                        _ => {}
                    },
                );
                (res, resolved_cmd, cancel_req)
            };

            // Only auto-dispatch when BOTH hypothesis confidence gate and speaker gate passed.
            // Voice never gets a shortcut past Target policy, confirmation, OTP, or audit.db.
            if stop_res.cancelled {
                return;
            }
            if let Some(msg) = stt_failure_msg {
                voice.lock().await.publish_outcome(
                    drained.owner_conn_id,
                    libofo_node::HeardDispatchedPreview {
                        surface_id: drained.surface_id.clone(),
                        heard_text: String::new(),
                        dispatched_message: msg.to_owned(),
                        confidence: None,
                        hypothesis_gate: None,
                        speaker_gate: None,
                        challenge_id: None,
                        otp_required: false,
                        tier: None,
                    },
                );
                return;
            }
            let ctx = CommandContext {
                peer_uid: None,
                peer_pid: None,
                mode: runtime.node().mode(),
                authenticated_source_node: None,
                session_id: None,
            };
            if let Some(cancel) = pending_cancel {
                let _ = runtime.command_handler().handle_cancel(ctx, cancel).await;
                return;
            }
            if stop_res.hypothesis_gate == Some(HypothesisGateDecision::Pass)
                && stop_res.speaker_gate == Some(SpeakerGateDecision::Allow)
                && let Some(mut resolved) = pending_resolved
            {
                let heard_text = stop_res
                    .utterance
                    .as_ref()
                    .and_then(|u| u.hypotheses.first())
                    .map(|h| h.text.clone())
                    .unwrap_or_default();
                let self_id = *runtime.node().identity().node_id();
                let mentions_self = libofo_node::mentions_local_target(&heard_text);
                let is_self_target =
                    matches!(&resolved.target, TargetRef::Node(n) if n.node_id == self_id);
                if is_self_target
                    && !mentions_self
                    && resolved.capability != ofo_catalog::CapabilityId::ControlKill
                    && let Some(cdb) = runtime.node().controller_db()
                    && let Ok(Some(active_id)) = cdb.active_target()
                    && active_id != self_id
                    && let Ok(Some(peer)) = cdb.get_peer(&active_id)
                {
                    resolved.target = TargetRef::Node(ofo_controller::ResolvedNode {
                        node_id: active_id,
                        display_name: libofo_node::peer_label_or_short(
                            &peer.name,
                            &peer.display_id,
                        ),
                        is_self: false,
                    });
                }
                let target_label = match &resolved.target {
                    TargetRef::Node(n) if n.node_id == self_id => "local".to_owned(),
                    other => other.display_label().to_owned(),
                };
                let pending_commands = build_voice_command_frames(&resolved);
                let target_count = pending_commands.len();
                let mut frames = Vec::new();
                for (_target_node, cmd) in pending_commands {
                    let res_frames = runtime
                        .command_handler()
                        .handle_command(ctx.clone(), cmd)
                        .await;
                    frames.extend(res_frames);
                }
                let outcome_msg = if let Some(pb::Frame {
                    body: Some(pb::frame::Body::Error(err)),
                    ..
                }) = frames
                    .iter()
                    .find(|f| matches!(f.body, Some(pb::frame::Body::Error(_))))
                {
                    format!("Not sent: {}", err.message)
                } else if let Some(pb::Frame {
                    body: Some(pb::frame::Body::Result(r)),
                    ..
                }) = frames
                    .iter()
                    .find(|f| matches!(f.body, Some(pb::frame::Body::Result(_))))
                {
                    if r.status == pb::Status::Ok as i32 {
                        let done =
                            ofo_controller::human_action_done(resolved.capability, &resolved.args);
                        if target_count > 1 {
                            format!("Done: {done} ({target_count} Targets).")
                        } else {
                            format!("Done: {done}.")
                        }
                    } else if let Some(msg) = r.values.iter().find_map(|a| {
                        (a.name == "message")
                            .then_some(&a.value)
                            .and_then(|v| match v {
                                Some(pb::arg::Value::StringValue(s)) if !s.trim().is_empty() => {
                                    Some(s.clone())
                                }
                                _ => None,
                            })
                    }) {
                        msg
                    } else if r.status == pb::Status::Cancelled as i32 {
                        "Cancelled.".to_owned()
                    } else {
                        "Request failed.".to_owned()
                    }
                } else {
                    "No response from target.".to_owned()
                };
                voice.lock().await.publish_outcome(
                    drained.owner_conn_id,
                    libofo_node::HeardDispatchedPreview {
                        surface_id: drained.surface_id.clone(),
                        heard_text,
                        dispatched_message: format!("Target: {target_label}\n{outcome_msg}"),
                        confidence: None,
                        hypothesis_gate: stop_res.hypothesis_gate,
                        speaker_gate: stop_res.speaker_gate,
                        challenge_id: None,
                        otp_required: false,
                        tier: Some(resolved.tier.as_u8()),
                    },
                );
            }
        });
    }
}
