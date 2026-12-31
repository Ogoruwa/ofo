#![cfg(feature = "voice")]

use std::sync::Arc;

use libofo_node::{
    MAX_CAPTURE_DURATION_MS, ManualClockSource, VoiceControlEvent, VoiceController,
    VoiceSessionError,
};
use ofo_catalog::CapabilityId;
use ofo_controller::{IntentPipeline, PeerDirectory, PipelineOutcome, SessionManager};
use ofo_voice::{
    AudioFrame, FrameDenoiser, HypothesisGateDecision, KeywordSpotter, MONO_CHANNELS,
    SAMPLE_RATE_HZ, SpeakerEmbedding, SpeakerVerifier, StreamingStt, SttHypothesis,
    VoiceActivityDetector, VoiceLifecycleEvent, VoicePipeline, VoicePipelineError,
};

struct NoopDenoiser;
impl FrameDenoiser for NoopDenoiser {
    fn denoise(&mut self, _frame: &mut AudioFrame) -> Result<(), VoicePipelineError> {
        Ok(())
    }
}

struct AlwaysSpeechVad;
impl VoiceActivityDetector for AlwaysSpeechVad {
    fn is_speech(&mut self, frame: &AudioFrame) -> Result<bool, VoicePipelineError> {
        Ok(!frame.is_empty())
    }
}

struct NeverKws;
impl KeywordSpotter for NeverKws {
    fn detect(&mut self, _frame: &AudioFrame) -> Result<bool, VoicePipelineError> {
        Ok(false)
    }
}

struct FixedStt {
    text: &'static str,
    confidence: Option<f32>,
}
impl StreamingStt for FixedStt {
    fn transcribe(
        &mut self,
        _frames: &[AudioFrame],
    ) -> Result<Vec<SttHypothesis>, VoicePipelineError> {
        Ok(vec![SttHypothesis {
            text: self.text.to_owned(),
            confidence: self.confidence,
        }])
    }
}

struct FixedSpeaker;
impl SpeakerVerifier for FixedSpeaker {
    fn extract_embedding(
        &mut self,
        _frames: &[AudioFrame],
    ) -> Result<SpeakerEmbedding, VoicePipelineError> {
        Ok(SpeakerEmbedding::new(vec![1.0, 0.0]))
    }
}

fn make_frame(sample: f32) -> AudioFrame {
    AudioFrame::from_f32(vec![sample; 16], SAMPLE_RATE_HZ, MONO_CHANNELS).unwrap()
}

fn make_voice_pipeline(
    text: &'static str,
    confidence: Option<f32>,
) -> VoicePipeline<NoopDenoiser, AlwaysSpeechVad, NeverKws, FixedStt, FixedSpeaker> {
    VoicePipeline::new(
        true,
        NoopDenoiser,
        AlwaysSpeechVad,
        NeverKws,
        FixedStt { text, confidence },
        FixedSpeaker,
        0.55,
    )
    .unwrap()
}

#[test]
fn target_only_node_never_opens_mic() {
    let clock = Arc::new(ManualClockSource::new(1_000));
    let mut vc = VoiceController::new(false, clock);

    assert!(matches!(
        vc.start_capture(1, "main"),
        Err(VoiceSessionError::ControllerRoleRequired)
    ));
    assert!(matches!(
        vc.push_audio_frame(1, make_frame(0.5)),
        Err(VoiceSessionError::ControllerRoleRequired)
    ));
    assert!(matches!(
        vc.cancel_capture(1),
        Err(VoiceSessionError::ControllerRoleRequired)
    ));
    assert!(!vc.is_mic_active());
}

#[test]
fn pause_blocks_new_captures_but_never_cancels_active_capture() {
    let clock = Arc::new(ManualClockSource::new(1_000));
    let mut vc = VoiceController::new(true, clock);
    let mut pub_rx = vc.subscribe_public();

    // Pause while a capture is in flight: capture keeps running, buffers intact.
    vc.start_capture(1, "main").unwrap();
    vc.set_paused(true).unwrap();
    assert!(vc.is_mic_active());
    vc.push_audio_frame(1, make_frame(0.5)).unwrap();
    assert_eq!(vc.standby_state(), ofo_voice::StandbyState::PausedWarm);

    // Finishing the active capture is still allowed while paused.
    vc.cancel_capture(1).unwrap();

    // New captures are rejected until resumed.
    assert!(matches!(
        vc.check_can_start(),
        Err(VoiceSessionError::Paused)
    ));
    assert!(matches!(
        vc.start_capture(1, "main"),
        Err(VoiceSessionError::Paused)
    ));

    vc.set_paused(false).unwrap();
    assert_eq!(vc.standby_state(), ofo_voice::StandbyState::Active);
    vc.start_capture(1, "main").unwrap();

    let mut standby_events = Vec::new();
    while let Ok(ev) = pub_rx.try_recv() {
        if let VoiceControlEvent::Standby { paused } = ev {
            standby_events.push(paused);
        }
    }
    assert_eq!(standby_events, vec![true, false]);
}

#[test]
fn target_only_node_cannot_pause() {
    let clock = Arc::new(ManualClockSource::new(1_000));
    let mut vc = VoiceController::new(false, clock);
    assert!(matches!(
        vc.set_paused(true),
        Err(VoiceSessionError::ControllerRoleRequired)
    ));
}

#[test]
fn single_flight_busy_ownership_and_disconnect_cleanup() {
    let clock = Arc::new(ManualClockSource::new(1_000));
    let mut vc = VoiceController::new(true, clock);
    let mut pub_rx = vc.subscribe_public();

    vc.start_capture(1, "main").unwrap();
    assert!(vc.is_mic_active());
    assert_eq!(
        pub_rx.try_recv().unwrap(),
        VoiceControlEvent::MicActive { active: true }
    );

    // Second connection gets Busy error.
    assert!(matches!(
        vc.start_capture(2, "hud"),
        Err(VoiceSessionError::Busy)
    ));

    // Second connection cannot push frames or cancel connection 1's capture.
    assert!(matches!(
        vc.push_audio_frame(2, make_frame(0.5)),
        Err(VoiceSessionError::NotOwner)
    ));
    assert!(matches!(
        vc.cancel_capture(2),
        Err(VoiceSessionError::NotOwner)
    ));

    vc.push_audio_frame(1, make_frame(0.5)).unwrap();

    // Disconnecting owner immediately stops capture and notifies subscribers.
    vc.on_connection_closed(1);
    assert!(!vc.is_mic_active());

    let mut saw_mic_inactive = false;
    while let Ok(ev) = pub_rx.try_recv() {
        if ev == (VoiceControlEvent::MicActive { active: false }) {
            saw_mic_inactive = true;
        }
    }
    assert!(saw_mic_inactive);
}

#[test]
fn capture_expires_after_30_seconds_on_sleep_counting_clock() {
    let clock = Arc::new(ManualClockSource::new(10_000));
    let mut vc = VoiceController::new(true, clock.clone());
    let mut pub_rx = vc.subscribe_public();

    vc.start_capture(1, "main").unwrap();
    assert!(vc.is_mic_active());
    let _ = pub_rx.try_recv(); // MicActive { active: true }

    clock.advance(MAX_CAPTURE_DURATION_MS);
    assert!(matches!(
        vc.push_audio_frame(1, make_frame(0.5)),
        Err(VoiceSessionError::CaptureTimedOut {
            max_ms: MAX_CAPTURE_DURATION_MS
        })
    ));
    assert!(!vc.is_mic_active());

    let mut events = Vec::new();
    while let Ok(ev) = pub_rx.try_recv() {
        events.push(ev);
    }
    assert!(events.contains(&VoiceControlEvent::MicActive { active: false }));
}

#[test]
fn event_order_preview_isolation_and_transcript_reaches_intent_pipeline() {
    let clock = Arc::new(ManualClockSource::new(5_000));
    let mut vc = VoiceController::new(true, clock);

    let mut ui_a_pub = vc.subscribe_public();
    let mut ui_b_pub = vc.subscribe_public();
    let mut ui_a_preview = vc.register_session(1);
    let mut ui_b_preview = vc.register_session(2);

    let mut voice_pipe = make_voice_pipeline("mute", Some(0.92));
    let intent_pipe = IntentPipeline::new();
    let mut sessions = SessionManager::new();
    let directory = PeerDirectory::new([1u8; 32], "office-laptop", false);

    vc.start_capture(1, "main").unwrap();
    vc.push_audio_frame(1, make_frame(0.6)).unwrap();

    let stop_res = vc
        .stop_capture(
            1,
            &mut voice_pipe,
            &intent_pipe,
            &mut sessions,
            &directory,
            None,
            0.85,
        )
        .unwrap();

    let output = stop_res.pipeline_output.expect("intent output expected");
    match output.outcome {
        PipelineOutcome::Ready(cmd) => {
            assert_eq!(cmd.capability, CapabilityId::AudioMute);
        }
        other => panic!("expected Ready(AudioMute), got {other:?}"),
    }

    // Both UI sessions see MicActive + lifecycle events in exact order.
    let mut events_a = Vec::new();
    while let Ok(ev) = ui_a_pub.try_recv() {
        events_a.push(ev);
    }
    let mut events_b = Vec::new();
    while let Ok(ev) = ui_b_pub.try_recv() {
        events_b.push(ev);
    }
    assert_eq!(events_a, events_b);
    assert!(matches!(
        events_a[0],
        VoiceControlEvent::MicActive { active: true }
    ));
    assert!(matches!(
        events_a[1],
        VoiceControlEvent::MicActive { active: false }
    ));
    assert!(matches!(
        events_a[2],
        VoiceControlEvent::Lifecycle(VoiceLifecycleEvent::ListeningStarted)
    ));
    assert!(matches!(
        events_a[3],
        VoiceControlEvent::Lifecycle(VoiceLifecycleEvent::ListeningEnded { .. })
    ));
    assert!(matches!(
        events_a[4],
        VoiceControlEvent::Lifecycle(VoiceLifecycleEvent::Parsed {
            hypothesis_count: 1,
            top_confidence: Some(0.92),
        })
    ));
    assert!(matches!(
        events_a[5],
        VoiceControlEvent::Lifecycle(VoiceLifecycleEvent::Dispatched { .. })
    ));
    assert!(matches!(
        events_a[6],
        VoiceControlEvent::Lifecycle(VoiceLifecycleEvent::Completed {
            succeeded: true,
            ..
        })
    ));

    // Ephemeral preview goes ONLY to owning session (ui_a), NEVER ui_b.
    let preview = ui_a_preview.try_recv().expect("owner must receive preview");
    assert_eq!(preview.surface_id, "main");
    assert_eq!(preview.heard_text, "mute");
    assert!(
        ui_b_preview.try_recv().is_err(),
        "other UI session must NEVER receive preview"
    );

    let dbg = format!("{preview:?}");
    assert!(
        !dbg.contains("mute"),
        "preview Debug must redact transcript"
    );
    assert!(dbg.contains("[redacted]"));
}

#[test]
fn tier2_transcript_with_missing_confidence_requires_confirmation() {
    let clock = Arc::new(ManualClockSource::new(5_000));
    let mut vc = VoiceController::new(true, clock);
    let mut voice_pipe = make_voice_pipeline("restart", None);
    let intent_pipe = IntentPipeline::new();
    let mut sessions = SessionManager::new();
    let directory = PeerDirectory::new([1u8; 32], "office-laptop", false);

    vc.start_capture(1, "main").unwrap();
    vc.push_audio_frame(1, make_frame(0.6)).unwrap();

    let stop_res = vc
        .stop_capture(
            1,
            &mut voice_pipe,
            &intent_pipe,
            &mut sessions,
            &directory,
            None,
            0.85,
        )
        .unwrap();

    assert_eq!(
        stop_res.hypothesis_gate,
        Some(HypothesisGateDecision::RequireConfirmation),
        "Tier 2+ with missing STT confidence must require explicit confirmation"
    );
}

#[test]
fn cancel_capture_wipes_audio_and_emits_failed_completion() {
    let clock = Arc::new(ManualClockSource::new(5_000));
    let mut vc = VoiceController::new(true, clock);
    let mut pub_rx = vc.subscribe_public();

    vc.start_capture(1, "main").unwrap();
    vc.push_audio_frame(1, make_frame(0.6)).unwrap();
    vc.cancel_capture(1).unwrap();
    assert!(!vc.is_mic_active());

    let mut events = Vec::new();
    while let Ok(ev) = pub_rx.try_recv() {
        events.push(ev);
    }
    assert!(matches!(
        events[0],
        VoiceControlEvent::MicActive { active: true }
    ));
    assert!(matches!(
        events[1],
        VoiceControlEvent::Lifecycle(VoiceLifecycleEvent::ListeningEnded { .. })
    ));
    assert!(matches!(
        events[2],
        VoiceControlEvent::Lifecycle(VoiceLifecycleEvent::Completed {
            succeeded: false,
            ..
        })
    ));
    assert!(matches!(
        events[3],
        VoiceControlEvent::MicActive { active: false }
    ));
}

#[test]
fn proactive_timeout_fires_with_zero_incoming_frames_and_never_runs_stt() {
    use std::cell::Cell;
    use std::rc::Rc;

    struct CountingStt(Rc<Cell<usize>>);
    impl StreamingStt for CountingStt {
        fn transcribe(
            &mut self,
            _frames: &[AudioFrame],
        ) -> Result<Vec<SttHypothesis>, VoicePipelineError> {
            self.0.set(self.0.get() + 1);
            Ok(vec![SttHypothesis {
                text: "mute".to_owned(),
                confidence: Some(0.95),
            }])
        }
    }

    let stt_calls = Rc::new(Cell::new(0));
    let clock = Arc::new(ManualClockSource::new(10_000));
    let mut vc = VoiceController::new(true, clock.clone());
    let mut pub_rx = vc.subscribe_public();

    vc.start_capture(1, "main").unwrap();
    let _ = pub_rx.try_recv(); // MicActive { active: true }

    // Advance clock past 30 s with ZERO incoming frames and check proactively.
    clock.advance(MAX_CAPTURE_DURATION_MS);
    assert!(vc.check_timeout(), "proactive timeout must fire");
    assert!(!vc.is_mic_active());
    assert_eq!(stt_calls.get(), 0, "timeout must not trigger STT");

    // Timeout must emit TimedOut -> Completed(succeeded=false) -> MicActive(false)
    // and must NOT emit ListeningEnded (which flashes "Processing" in UIs).
    let mut events = Vec::new();
    while let Ok(ev) = pub_rx.try_recv() {
        events.push(ev);
    }
    assert!(
        matches!(events.first(), Some(VoiceControlEvent::TimedOut)),
        "expected TimedOut first, got {events:?}"
    );
    assert!(
        !events.iter().any(|e| matches!(
            e,
            VoiceControlEvent::Lifecycle(VoiceLifecycleEvent::ListeningEnded { .. })
        )),
        "timeout must not emit ListeningEnded, got {events:?}"
    );
    assert!(events.iter().any(|e| matches!(
        e,
        VoiceControlEvent::Lifecycle(VoiceLifecycleEvent::Completed {
            succeeded: false,
            ..
        })
    )));
    assert!(matches!(
        events.last(),
        Some(VoiceControlEvent::MicActive { active: false })
    ));

    // Subsequent stop fails because capture was already expired & wiped.
    let mut voice_pipe = VoicePipeline::new(
        true,
        NoopDenoiser,
        AlwaysSpeechVad,
        NeverKws,
        CountingStt(Rc::clone(&stt_calls)),
        FixedSpeaker,
        0.55,
    )
    .unwrap();
    let intent_pipe = IntentPipeline::new();
    let mut sessions = SessionManager::new();
    let directory = PeerDirectory::new([1u8; 32], "office-laptop", false);
    assert!(matches!(
        vc.stop_capture(
            1,
            &mut voice_pipe,
            &intent_pipe,
            &mut sessions,
            &directory,
            None,
            0.85,
        ),
        Err(VoiceSessionError::NotActive)
    ));
    assert_eq!(stt_calls.get(), 0);
}

#[test]
fn cancel_after_stop_before_dispatch_prevents_dispatch() {
    let clock = Arc::new(ManualClockSource::new(5_000));
    let mut vc = VoiceController::new(true, clock);
    let mut pub_rx = vc.subscribe_public();

    vc.start_capture(1, "main").unwrap();
    vc.push_audio_frame(1, make_frame(0.5)).unwrap();

    // Stop drains capture into in-flight processing state.
    let mut drained = vc.take_for_processing(1).unwrap();
    assert!(!vc.is_mic_active());

    // Cancel arrives AFTER stop but BEFORE dispatch.
    vc.cancel_capture(1).unwrap();

    let mut dispatched = false;
    let intent_pipe = IntentPipeline::new();
    let mut sessions = SessionManager::new();
    let directory = PeerDirectory::new([1u8; 32], "office-laptop", false);

    let res = vc.finish_processing(
        &mut drained,
        None,
        &intent_pipe,
        &mut sessions,
        &directory,
        0.85,
        |_| dispatched = true,
    );

    assert!(res.cancelled);
    assert!(!dispatched, "cancel before dispatch must prevent dispatch");
    assert!(res.pipeline_output.is_none());

    let mut saw_dispatched = false;
    while let Ok(ev) = pub_rx.try_recv() {
        if matches!(
            ev,
            VoiceControlEvent::Lifecycle(VoiceLifecycleEvent::Dispatched { .. })
        ) {
            saw_dispatched = true;
        }
    }
    assert!(
        !saw_dispatched,
        "Dispatched event must not be emitted when cancelled"
    );
}

#[tokio::test]
async fn ipc_rejects_audio_push_admin_voice_and_ignores_spoofed_conn_id() {
    use libofo_node::{
        ADMIN_SOCK_NAME, AdminServer, CONTROL_SOCK_NAME, ControlServer, IpcClient, NodeMode,
        OfoNode, OfoNodeRuntime,
    };
    use ofo_proto::pb;
    use tempfile::TempDir;
    use tokio::sync::{Mutex, watch};

    let dir = TempDir::new().unwrap();
    let data_dir = dir.path().join("node");
    let node = Arc::new(OfoNode::open(&data_dir, NodeMode::Controller).unwrap());
    let runtime = Arc::new(OfoNodeRuntime::builder(node).build());
    let clock = Arc::new(ManualClockSource::new(1_000));
    let vc = Arc::new(Mutex::new(VoiceController::new(true, clock)));

    let control_path = data_dir.join(CONTROL_SOCK_NAME);
    let admin_path = data_dir.join(ADMIN_SOCK_NAME);
    let control_server = ControlServer::bind(&control_path, runtime.clone())
        .unwrap()
        .with_voice(Arc::clone(&vc));
    let admin_server = AdminServer::bind(&admin_path, runtime).unwrap();

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let c_task = tokio::spawn(control_server.serve(shutdown_rx.clone()));
    let a_task = tokio::spawn(admin_server.serve(shutdown_rx));

    let make_cmd = |cap: &str, args: Vec<pb::Arg>| pb::Frame {
        freshness_token: None,
        body: Some(pb::frame::Body::Command(pb::Command {
            meta: Some(pb::RequestMeta {
                id: vec![1; 16],
                protocol_version: 1,
                target_node: Vec::new(),
                freshness_token: Vec::new(),
                user_id: String::new(),
                auth_method: pb::AuthMethod::DeviceUnlock as i32,
                origin: pb::Origin::Text as i32,
                issued_at_unix_ms: 1_000,
                dry_run: false,
            }),
            capability: cap.to_owned(),
            args,
            batch_id: None,
        })),
    };

    // 1. admin.sock rejects all voice.* operations.
    let mut admin_client = IpcClient::connect(&admin_path).await.unwrap();
    let resp = admin_client
        .request(make_cmd("voice.start", Vec::new()))
        .await
        .unwrap();
    assert!(matches!(
        resp.body,
        Some(pb::frame::Body::Error(pb::Error { code, .. })) if code == pb::ErrorCode::Denied as i32
    ));

    // 2. control.sock rejects voice.push_audio (raw audio never crosses IPC).
    let mut client1 = IpcClient::connect(&control_path).await.unwrap();
    let resp = client1
        .request(make_cmd("voice.push_audio", Vec::new()))
        .await
        .unwrap();
    assert!(matches!(
        resp.body,
        Some(pb::frame::Body::Error(pb::Error { code, .. })) if code == pb::ErrorCode::InvalidArgs as i32
    ));

    // 3. client1 starts capture; client2 tries to cancel with spoofed conn_id=1 -> Denied!
    let resp = client1
        .request(make_cmd("voice.start", Vec::new()))
        .await
        .unwrap();
    assert!(matches!(resp.body, Some(pb::frame::Body::Result(_))));
    assert!(vc.lock().await.is_mic_active());

    let mut client2 = IpcClient::connect(&control_path).await.unwrap();
    let spoofed = make_cmd(
        "voice.cancel",
        vec![pb::Arg {
            name: "conn_id".to_owned(),
            value: Some(pb::arg::Value::IntValue(1)),
        }],
    );
    let resp = client2.request(spoofed).await.unwrap();
    assert!(matches!(
        resp.body,
        Some(pb::frame::Body::Error(pb::Error { code, .. })) if code == pb::ErrorCode::Denied as i32
    ));
    assert!(vc.lock().await.is_mic_active());

    // 4. Disconnecting client1 automatically stops the capture.
    drop(client1);
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(!vc.lock().await.is_mic_active());

    let _ = shutdown_tx.send(true);
    let _ = c_task.await;
    let _ = a_task.await;
}

#[tokio::test]
async fn voice_tier2_transcript_reaches_target_policy_and_requires_confirmation() {
    use ofo_catalog::Tier;
    use ofo_proto::pb;
    use ofo_target::{
        AdapterRegistry, AllowlistConfig, ControllerGrant, ManualClock, ProcessExecutor,
        StaticPolkitChecker, TargetEngine, TargetPolicy,
    };

    let ctrl_id = [0xAA; 32];
    let target_id = [0xBB; 32];
    let clock = Arc::new(ManualClockSource::new(5_000));
    let mut vc = VoiceController::new(true, clock);

    let mut voice_pipe = make_voice_pipeline("restart", Some(0.95));
    let intent_pipe = IntentPipeline::new();
    let mut sessions = SessionManager::new();
    let directory = PeerDirectory::new(target_id, "office-laptop", false);

    vc.start_capture(1, "main").unwrap();
    vc.push_audio_frame(1, make_frame(0.7)).unwrap();

    let stop_res = vc
        .stop_capture(
            1,
            &mut voice_pipe,
            &intent_pipe,
            &mut sessions,
            &directory,
            None,
            0.85,
        )
        .unwrap();

    let output = stop_res.pipeline_output.expect("pipeline output expected");
    let (cap_id, proto_args) = match output.outcome {
        PipelineOutcome::Ready(cmd) => (cmd.capability, cmd.to_proto_args()),
        PipelineOutcome::NeedsConfirmation {
            capability, args, ..
        } => {
            let mut out = Vec::new();
            for a in args {
                out.push(pb::Arg {
                    name: a.name,
                    value: None,
                });
            }
            (capability, out)
        }
        other => panic!("expected Ready or NeedsConfirmation for restart, got {other:?}"),
    };
    assert_eq!(cap_id.def().tier, Tier::Disruptive);

    // Send through real TargetEngine normal Command path with an explicit grant.
    let mut policy = TargetPolicy::new();
    policy.set_grant(
        ctrl_id,
        ControllerGrant {
            max_tier: Tier::Disruptive,
            allowed_capabilities: [cap_id].into_iter().collect(),
            allow_kill: false,
        },
    );
    let adapters = AdapterRegistry::new(
        ProcessExecutor::new(),
        Arc::new(AllowlistConfig::default()),
        Arc::new(StaticPolkitChecker(true)),
    );
    let target_clock = Arc::new(ManualClock::new(10_000));
    let engine = TargetEngine::new(target_id, adapters)
        .with_clock(target_clock)
        .with_policy(policy);
    let token = engine.issue_freshness_token(ctrl_id).unwrap();

    let cmd = pb::Command {
        meta: Some(pb::RequestMeta {
            id: vec![0x42; 16],
            protocol_version: 1,
            target_node: target_id.to_vec(),
            freshness_token: token.to_vec(),
            user_id: String::new(),
            auth_method: pb::AuthMethod::DeviceUnlock as i32,
            origin: pb::Origin::Voice as i32,
            issued_at_unix_ms: 10_000,
            dry_run: false,
        }),
        capability: cap_id.as_str().to_owned(),
        args: proto_args,
        batch_id: None,
    };

    let resp = engine.handle_command(ctrl_id, cmd).await;
    assert!(
        matches!(
            resp.into_frame_body(),
            pb::frame::Body::ConfirmationRequest(_)
        ),
        "Tier 2 voice command MUST NOT execute without Target confirmation"
    );
}

#[tokio::test]
async fn socket_stop_then_cancel_during_slow_stt_prevents_dispatch_and_stays_responsive() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use libofo_node::{
        CONTROL_SOCK_NAME, ControlServer, DrainedCapture, IpcClient, NodeMode, OfoNode,
        OfoNodeRuntime, VoiceStopProcessor,
    };
    use ofo_proto::pb;
    use ofo_voice::{SpeakerMatchOutcome, TriggerSource, UtteranceResult, VoiceTimingTelemetry};
    use tempfile::TempDir;
    use tokio::sync::{Mutex, Notify, watch};

    struct SlowFakeProcessor {
        stt_started: Arc<Notify>,
        stt_release: Arc<Notify>,
        stt_finished: Arc<Notify>,
        dispatch_count: Arc<AtomicUsize>,
    }

    impl VoiceStopProcessor for SlowFakeProcessor {
        fn spawn_stop(&self, mut drained: DrainedCapture, voice: Arc<Mutex<VoiceController>>) {
            let started = Arc::clone(&self.stt_started);
            let release = Arc::clone(&self.stt_release);
            let finished = Arc::clone(&self.stt_finished);
            let dispatch_count = Arc::clone(&self.dispatch_count);
            tokio::spawn(async move {
                started.notify_one();
                release.notified().await;

                let utt = UtteranceResult {
                    hypotheses: vec![SttHypothesis {
                        text: "mute".to_owned(),
                        confidence: Some(0.95),
                    }],
                    speaker_match: SpeakerMatchOutcome::NotEnrolled,
                    trigger_source: TriggerSource::PushToTalk,
                    timing: VoiceTimingTelemetry {
                        vad_ms: 5,
                        stt_ms: 50,
                        noise_rtt_ms: None,
                        exec_ms: None,
                    },
                };
                let intent_pipe = IntentPipeline::new();
                let mut sessions = SessionManager::new();
                let directory = PeerDirectory::new([1u8; 32], "office-laptop", false);

                let mut vc = voice.lock().await;
                let _ = vc.finish_processing(
                    &mut drained,
                    Some(utt),
                    &intent_pipe,
                    &mut sessions,
                    &directory,
                    0.85,
                    |_| {
                        dispatch_count.fetch_add(1, Ordering::SeqCst);
                    },
                );
                drop(vc);
                finished.notify_one();
            });
        }
    }

    let dir = TempDir::new().unwrap();
    let data_dir = dir.path().join("node");
    let node = Arc::new(OfoNode::open(&data_dir, NodeMode::Controller).unwrap());
    let runtime = Arc::new(OfoNodeRuntime::builder(node).build());
    let clock = Arc::new(ManualClockSource::new(1_000));
    let vc = Arc::new(Mutex::new(VoiceController::new(true, clock)));

    let stt_started = Arc::new(Notify::new());
    let stt_release = Arc::new(Notify::new());
    let stt_finished = Arc::new(Notify::new());
    let dispatch_count = Arc::new(AtomicUsize::new(0));

    let processor = Arc::new(SlowFakeProcessor {
        stt_started: Arc::clone(&stt_started),
        stt_release: Arc::clone(&stt_release),
        stt_finished: Arc::clone(&stt_finished),
        dispatch_count: Arc::clone(&dispatch_count),
    });

    let control_path = data_dir.join(CONTROL_SOCK_NAME);
    let server = ControlServer::bind(&control_path, runtime)
        .unwrap()
        .with_voice(Arc::clone(&vc))
        .with_voice_processor(processor);

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let server_task = tokio::spawn(server.serve(shutdown_rx));

    let make_cmd = |cap: &str| pb::Frame {
        freshness_token: None,
        body: Some(pb::frame::Body::Command(pb::Command {
            meta: Some(pb::RequestMeta {
                id: vec![2; 16],
                protocol_version: 1,
                target_node: Vec::new(),
                freshness_token: Vec::new(),
                user_id: String::new(),
                auth_method: pb::AuthMethod::DeviceUnlock as i32,
                origin: pb::Origin::Voice as i32,
                issued_at_unix_ms: 1_000,
                dry_run: false,
            }),
            capability: cap.to_owned(),
            args: Vec::new(),
            batch_id: None,
        })),
    };

    let mut client = IpcClient::connect(&control_path).await.unwrap();
    let start_resp = client.request(make_cmd("voice.start")).await.unwrap();
    assert!(matches!(start_resp.body, Some(pb::frame::Body::Result(_))));

    // Send voice.stop; returns immediately while slow STT is blocked on stt_release.
    let stop_resp = client.request(make_cmd("voice.stop")).await.unwrap();
    assert!(matches!(stop_resp.body, Some(pb::frame::Body::Result(_))));
    stt_started.notified().await;

    // Timeout watchdog can still acquire the lock immediately (not blocked by STT).
    assert!(!vc.lock().await.check_timeout());

    // Send voice.cancel on the SAME connection while slow STT is still running.
    let cancel_resp = client.request(make_cmd("voice.cancel")).await.unwrap();
    assert!(matches!(cancel_resp.body, Some(pb::frame::Body::Result(_))));

    // Release slow STT and confirm dispatch never happened.
    stt_release.notify_one();
    stt_finished.notified().await;
    assert_eq!(
        dispatch_count.load(Ordering::SeqCst),
        0,
        "cancel after stop during slow STT MUST prevent dispatch"
    );

    let _ = shutdown_tx.send(true);
    let _ = server_task.await;
}

#[tokio::test]
async fn socket_lifecycle_events_reach_all_subscribers_and_preview_only_owner() {
    use libofo_node::{
        CONTROL_SOCK_NAME, ControlServer, DrainedCapture, IpcClient, NodeMode, OfoNode,
        OfoNodeRuntime, VoiceStopProcessor,
    };
    use ofo_proto::pb;
    use ofo_voice::{SpeakerMatchOutcome, TriggerSource, UtteranceResult, VoiceTimingTelemetry};
    use tempfile::TempDir;
    use tokio::sync::{Mutex, watch};

    struct QuickProcessor;
    impl VoiceStopProcessor for QuickProcessor {
        fn spawn_stop(&self, mut drained: DrainedCapture, voice: Arc<Mutex<VoiceController>>) {
            tokio::spawn(async move {
                let utt = UtteranceResult {
                    hypotheses: vec![SttHypothesis {
                        text: "mute".to_owned(),
                        confidence: Some(0.95),
                    }],
                    speaker_match: SpeakerMatchOutcome::NotEnrolled,
                    trigger_source: TriggerSource::PushToTalk,
                    timing: VoiceTimingTelemetry {
                        vad_ms: 4,
                        stt_ms: 20,
                        noise_rtt_ms: None,
                        exec_ms: None,
                    },
                };
                let intent_pipe = IntentPipeline::new();
                let mut sessions = SessionManager::new();
                let directory = PeerDirectory::new([1u8; 32], "office-laptop", false);
                let mut vc = voice.lock().await;
                let _ = vc.finish_processing(
                    &mut drained,
                    Some(utt),
                    &intent_pipe,
                    &mut sessions,
                    &directory,
                    0.85,
                    |_| {},
                );
            });
        }
    }

    let dir = TempDir::new().unwrap();
    let data_dir = dir.path().join("node");
    let node = Arc::new(OfoNode::open(&data_dir, NodeMode::Controller).unwrap());
    let runtime = Arc::new(OfoNodeRuntime::builder(node).build());
    let clock = Arc::new(ManualClockSource::new(1_000));
    let vc = Arc::new(Mutex::new(VoiceController::new(true, clock)));

    let control_path = data_dir.join(CONTROL_SOCK_NAME);
    let server = ControlServer::bind(&control_path, runtime)
        .unwrap()
        .with_voice(Arc::clone(&vc))
        .with_voice_processor(Arc::new(QuickProcessor));

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let server_task = tokio::spawn(server.serve(shutdown_rx));

    let make_cmd = |cap: &str| pb::Frame {
        freshness_token: None,
        body: Some(pb::frame::Body::Command(pb::Command {
            meta: Some(pb::RequestMeta {
                id: vec![3; 16],
                protocol_version: 1,
                target_node: Vec::new(),
                freshness_token: Vec::new(),
                user_id: String::new(),
                auth_method: pb::AuthMethod::DeviceUnlock as i32,
                origin: pb::Origin::Voice as i32,
                issued_at_unix_ms: 1_000,
                dry_run: false,
            }),
            capability: cap.to_owned(),
            args: Vec::new(),
            batch_id: None,
        })),
    };

    let mut owner = IpcClient::connect(&control_path).await.unwrap();
    let mut observer = IpcClient::connect(&control_path).await.unwrap();

    let sub1 = owner.request(make_cmd("voice.subscribe")).await.unwrap();
    let sub2 = observer.request(make_cmd("voice.subscribe")).await.unwrap();
    assert!(matches!(sub1.body, Some(pb::frame::Body::Result(_))));
    assert!(matches!(sub2.body, Some(pb::frame::Body::Result(_))));

    // Owner sends start and stop without swallowing interleaved Event frames.
    let mut owner_events = Vec::new();
    owner.send_frame(make_cmd("voice.start")).await.unwrap();
    let mut owner_started = false;
    while !owner_started {
        let f = owner.next_frame().await.unwrap();
        match f.body {
            Some(pb::frame::Body::Result(_)) => owner_started = true,
            Some(pb::frame::Body::Event(ev)) => owner_events.push(ev.name),
            _ => {}
        }
    }
    owner.send_frame(make_cmd("voice.stop")).await.unwrap();

    async fn collect_events(client: &mut IpcClient, wait_for_preview: bool) -> Vec<String> {
        let mut names = Vec::new();
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(250);
        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout(std::time::Duration::from_millis(80), client.next_frame())
                .await
            {
                Ok(Ok(frame)) => {
                    if let Some(pb::frame::Body::Event(ev)) = frame.body {
                        let is_preview = ev.name == "voice.preview";
                        names.push(ev.name);
                        if wait_for_preview && is_preview {
                            break;
                        }
                    }
                }
                _ => break,
            }
        }
        names
    }

    owner_events.extend(collect_events(&mut owner, false).await);
    let observer_events = collect_events(&mut observer, false).await;

    assert!(owner_events.contains(&"voice.mic_active".to_owned()));
    assert!(owner_events.contains(&"voice.dispatched".to_owned()));
    assert!(owner_events.contains(&"voice.completed".to_owned()));
    assert!(
        owner_events.contains(&"voice.preview".to_owned()),
        "owner must receive voice.preview"
    );

    assert!(observer_events.contains(&"voice.mic_active".to_owned()));
    assert!(observer_events.contains(&"voice.dispatched".to_owned()));
    assert!(observer_events.contains(&"voice.completed".to_owned()));
    assert!(
        !observer_events.contains(&"voice.preview".to_owned()),
        "observer MUST NEVER receive voice.preview"
    );

    let _ = shutdown_tx.send(true);
    let _ = server_task.await;
}

#[test]
fn unrecognized_command_does_not_emit_dispatched() {
    let clock = Arc::new(ManualClockSource::new(5_000));
    let mut vc = VoiceController::new(true, clock);
    let mut pub_rx = vc.subscribe_public();

    let mut voice_pipe = make_voice_pipeline("banana xylophone spaceship", Some(0.9));
    let intent_pipe = IntentPipeline::new();
    let mut sessions = SessionManager::new();
    let directory = PeerDirectory::new([1u8; 32], "office-laptop", false);

    vc.start_capture(1, "main").unwrap();
    vc.push_audio_frame(1, make_frame(0.5)).unwrap();

    let stop_res = vc
        .stop_capture(
            1,
            &mut voice_pipe,
            &intent_pipe,
            &mut sessions,
            &directory,
            None,
            0.85,
        )
        .unwrap();

    assert!(matches!(
        stop_res.pipeline_output.as_ref().map(|o| &o.outcome),
        Some(PipelineOutcome::Unmatched { .. })
    ));

    let mut saw_dispatched = false;
    let mut saw_completed_false = false;
    while let Ok(ev) = pub_rx.try_recv() {
        if matches!(
            ev,
            VoiceControlEvent::Lifecycle(VoiceLifecycleEvent::Dispatched { .. })
        ) {
            saw_dispatched = true;
        }
        if matches!(
            ev,
            VoiceControlEvent::Lifecycle(VoiceLifecycleEvent::Completed {
                succeeded: false,
                ..
            })
        ) {
            saw_completed_false = true;
        }
    }
    assert!(
        !saw_dispatched,
        "unrecognized command MUST NOT emit voice.dispatched"
    );
    assert!(saw_completed_false);
}

#[tokio::test]
async fn stop_after_timeout_returns_error_and_keeps_connection_open() {
    use libofo_node::{
        CONTROL_SOCK_NAME, ControlServer, IpcClient, NodeMode, OfoNode, OfoNodeRuntime,
    };
    use ofo_proto::pb;
    use tempfile::TempDir;
    use tokio::sync::{Mutex, watch};

    let dir = TempDir::new().unwrap();
    let data_dir = dir.path().join("node");
    let node = Arc::new(OfoNode::open(&data_dir, NodeMode::Controller).unwrap());
    let runtime = Arc::new(OfoNodeRuntime::builder(node).build());
    let clock = Arc::new(ManualClockSource::new(1_000));
    let vc = Arc::new(Mutex::new(VoiceController::new(true, clock.clone())));

    let control_path = data_dir.join(CONTROL_SOCK_NAME);
    let server = ControlServer::bind(&control_path, runtime)
        .unwrap()
        .with_voice(Arc::clone(&vc));

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let server_task = tokio::spawn(server.serve(shutdown_rx));

    let make_cmd = |cap: &str| pb::Frame {
        freshness_token: None,
        body: Some(pb::frame::Body::Command(pb::Command {
            meta: Some(pb::RequestMeta {
                id: vec![4; 16],
                protocol_version: 1,
                target_node: Vec::new(),
                freshness_token: Vec::new(),
                user_id: String::new(),
                auth_method: pb::AuthMethod::DeviceUnlock as i32,
                origin: pb::Origin::Voice as i32,
                issued_at_unix_ms: 1_000,
                dry_run: false,
            }),
            capability: cap.to_owned(),
            args: Vec::new(),
            batch_id: None,
        })),
    };

    let mut client = IpcClient::connect(&control_path).await.unwrap();
    let start_resp = client.request(make_cmd("voice.start")).await.unwrap();
    assert!(matches!(start_resp.body, Some(pb::frame::Body::Result(_))));

    // Expire capture proactively with zero incoming frames.
    clock.advance(MAX_CAPTURE_DURATION_MS);
    assert!(vc.lock().await.check_timeout());

    // Subsequent voice.stop returns a clear Error frame (does NOT close the socket).
    let stop_resp = client.request(make_cmd("voice.stop")).await.unwrap();
    assert!(matches!(stop_resp.body, Some(pb::frame::Body::Error(_))));

    // Connection is still open and serves a Ping/Pong.
    let pong = client
        .request(pb::Frame {
            freshness_token: None,
            body: Some(pb::frame::Body::Ping(pb::Ping {})),
        })
        .await
        .unwrap();
    assert!(matches!(pong.body, Some(pb::frame::Body::Pong(_))));

    let _ = shutdown_tx.send(true);
    let _ = server_task.await;
}
