//! Controller-role in-process push-to-talk voice capture and Control API routing.
//!
//! Raw audio never crosses local IPC (`control.sock` or `admin.sock`). Desktop mic capture
//! runs inside `ofod` (controller/dual role only); mobile embeds `libofo_node` in-process.
//! Ephemeral **Command receipt** previews go strictly to the owning UI session and are
//! never logged or written to `audit.db`.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ofo_catalog::Tier;
use ofo_controller::{
    IntentPipeline, PeerDirectory, PipelineInput, PipelineOutcome, PipelineOutput, SessionManager,
    UiSurfaceId,
};
use ofo_proto::pb;
use ofo_voice::{
    AudioFrame, FrameDenoiser, HypothesisGateDecision, KeywordSpotter, SpeakerEmbedding,
    SpeakerGateDecision, SpeakerVerifier, StandbyState, StreamingStt, TriggerSource,
    UtteranceResult, VoiceActivityDetector, VoiceLifecycleEvent, VoicePipeline, VoicePipelineError,
    VoiceTimingTelemetry, evaluate_hypothesis_gate, evaluate_speaker_gate, wipe_frames,
};
use thiserror::Error;
use tokio::sync::{broadcast, mpsc};

use crate::clock::ClockSource;

/// Maximum duration for a single push-to-talk capture (30 s on a sleep-counting clock).
pub const MAX_CAPTURE_DURATION_MS: u64 = 30_000;

/// Control API operation names for push-to-talk (never accepted on `admin.sock`).
pub mod voice_ops {
    pub const START: &str = "voice.start";
    pub const STOP: &str = "voice.stop";
    pub const CANCEL: &str = "voice.cancel";
    pub const SUBSCRIBE: &str = "voice.subscribe";
    pub const UNSUBSCRIBE: &str = "voice.unsubscribe";
    pub const CONFIRM: &str = "voice.confirm";
    /// Warm standby: rejects new triggers while models stay loaded. Never cancels an active capture.
    pub const PAUSE: &str = "voice.pause";
    pub const RESUME: &str = "voice.resume";
    /// Opt-in wake-word (KWS) toggle for controller/dual nodes.
    pub const SET_WAKE_WORD: &str = "voice.set_wake_word";
}

/// Asynchronous hook invoked by `control.sock` on `voice.stop` so slow STT runs off
/// the socket-reader task and never blocks `voice.cancel` or the 30 s timeout watchdog.
pub trait VoiceStopProcessor: Send + Sync {
    fn spawn_stop(&self, drained: DrainedCapture, voice: Arc<tokio::sync::Mutex<VoiceController>>);
}

/// Optional host microphone capture hook attached to `control.sock` (desktop `ofod`).
///
/// Called on `voice.start` before reporting `mic_active: true`; if `start` returns `Err`,
/// `voice.start` fails closed and never marks the mic active.
pub trait VoiceCaptureHook: Send + Sync {
    fn start(
        &self,
        conn_id: u64,
        voice: Arc<tokio::sync::Mutex<VoiceController>>,
    ) -> Result<(), String>;
    fn stop(&self, conn_id: u64);
    /// Stops any active capture immediately (used by the timeout watchdog and shutdown).
    fn stop_any(&self) {}
}

/// Optional host wake-word (KWS) hook attached to `control.sock` (desktop `ofod`).
pub trait VoiceWakeWordHook: Send + Sync {
    fn set_wake_word(&self, enabled: bool, wake_phrase: &str) -> Result<bool, String>;
}

/// Errors produced by [`VoiceController`].
#[derive(Debug, Error)]
pub enum VoiceSessionError {
    #[error(
        "voice capture requires controller or dual node role; target-only nodes never open the microphone"
    )]
    ControllerRoleRequired,

    #[error("microphone capture is already active for another session")]
    Busy,

    #[error("no active microphone capture")]
    NotActive,

    #[error("microphone capture belongs to a different connection")]
    NotOwner,

    #[error("microphone capture exceeded maximum duration of {max_ms} ms")]
    CaptureTimedOut { max_ms: u64 },

    #[error("microphone capture was cancelled before dispatch")]
    Cancelled,

    #[error("listening is paused; resume listening to start a new capture")]
    Paused,

    #[error("voice pipeline error: {0}")]
    Pipeline(#[from] VoicePipelineError),
}

/// Non-sensitive voice state broadcast to all subscribed UI sessions on `control.sock`.
///
/// Intentionally carries zero audio, zero transcript text, zero OTP codes, and zero passwords.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VoiceControlEvent {
    MicActive {
        active: bool,
    },
    /// Warm standby changed (`paused == true` is [`StandbyState::PausedWarm`]).
    Standby {
        paused: bool,
    },
    /// Active capture expired after `max_capture_duration_ms` without STT processing.
    TimedOut,
    Lifecycle(VoiceLifecycleEvent),
}

fn format_preview_message(outcome: &PipelineOutcome, message: &str) -> String {
    if message.starts_with("Target: ") {
        return message.to_owned();
    }
    let target = match outcome {
        PipelineOutcome::Ready(resolved) => Some(&resolved.target),
        PipelineOutcome::NeedsConfirmation { target, .. } => Some(target),
        PipelineOutcome::ConfirmationDecision { target, .. } => Some(target),
        PipelineOutcome::Cancel { target } => target.as_ref(),
        _ => None,
    };
    match target {
        Some(t) => {
            let label = match t {
                ofo_controller::TargetRef::Node(n) if n.is_self => "local".to_owned(),
                other => other.display_label().to_owned(),
            };
            format!("Target: {label}\n{message}")
        }
        None => message.to_owned(),
    }
}

/// Builds the live [`PeerDirectory`] for a Controller/Dual node from `controller.db`,
/// registering each peer's 4-word code name and short ID as aliases.
pub fn build_peer_directory(node: &crate::OfoNode) -> PeerDirectory {
    let self_id = *node.identity().node_id();
    let mut dir = PeerDirectory::new(
        self_id,
        node.identity().display_id(),
        !node.mode().has_target(),
    );
    if let Some(cdb) = node.controller_db()
        && let Ok(peers) = cdb.list_peers(false)
    {
        for p in peers {
            let phrase = crate::display::node_id_phrase(&p.node_id);
            let display_name = if p.name.trim().is_empty() {
                phrase.clone()
            } else {
                p.name
            };
            let info = ofo_controller::PeerInfo::new(p.node_id, display_name)
                .with_aliases(vec![phrase, crate::display::short_node_id(&p.display_id)]);
            dir.upsert_peer(info);
        }
    }
    dir
}

/// Collects deterministic hotword phrases from built-in catalog templates, this node's
/// display ID, paired peer names, and local aliases.
pub fn collect_hotword_phrases(node: &crate::OfoNode) -> Vec<String> {
    let mut phrases: Vec<String> = Vec::new();
    for cap in ofo_catalog::BUILTIN_CAPABILITIES {
        for tmpl in cap.utterance_templates {
            if !tmpl.contains('{') {
                phrases.push((*tmpl).to_owned());
            }
        }
    }
    phrases.push(node.identity().display_id().to_owned());
    if let Some(cdb) = node.controller_db() {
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
    phrases
}

/// Logs a privacy-safe stage code (never transcripts) when STT returns no hypotheses or fails,
/// and returns the user-facing **Command receipt** message to display.
pub fn classify_stt_failure<T>(
    res: &Result<Vec<T>, String>,
    vad_ms: u64,
    stt_ms: u64,
) -> Option<&'static str> {
    match res {
        Ok(h) if !h.is_empty() => None,
        Ok(_) => {
            eprintln!("ofo-voice: stt returned no hypotheses (vad_ms={vad_ms}, stt_ms={stt_ms})");
            Some("No speech detected. Try again or type a command.")
        }
        Err(err) => {
            let code = if err == "STT mutex poisoned" {
                "stt_mutex_poisoned"
            } else {
                "stt_transcribe_failed"
            };
            eprintln!("ofo-voice: stt failed (code={code}, vad_ms={vad_ms}, stt_ms={stt_ms})");
            Some("Speech recognition failed. Try again or type a command.")
        }
    }
}

/// Ephemeral in-memory **Command receipt** sent **only** to the UI session that
/// started the capture. Redacts text in `Debug` so transcripts never leak into logs.
#[derive(Clone, PartialEq)]
pub struct HeardDispatchedPreview {
    pub surface_id: String,
    pub heard_text: String,
    pub dispatched_message: String,
    pub confidence: Option<f32>,
    pub hypothesis_gate: Option<HypothesisGateDecision>,
    pub speaker_gate: Option<SpeakerGateDecision>,
    pub challenge_id: Option<String>,
    pub otp_required: bool,
    pub tier: Option<u8>,
}

impl fmt::Debug for HeardDispatchedPreview {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HeardDispatchedPreview")
            .field("surface_id", &self.surface_id)
            .field("heard_text", &"[redacted]")
            .field("dispatched_message", &"[redacted]")
            .field("confidence", &self.confidence)
            .field("hypothesis_gate", &self.hypothesis_gate)
            .field("speaker_gate", &self.speaker_gate)
            .field("has_challenge", &self.challenge_id.is_some())
            .field("otp_required", &self.otp_required)
            .field("tier", &self.tier)
            .finish()
    }
}

/// Result returned from [`VoiceController::stop_capture`].
pub struct VoiceStopResult {
    pub utterance: Option<UtteranceResult>,
    pub pipeline_output: Option<PipelineOutput>,
    pub hypothesis_gate: Option<HypothesisGateDecision>,
    pub speaker_gate: Option<SpeakerGateDecision>,
    pub cancelled: bool,
}

/// Active capture handle drained on `stop_capture` so transcription can run while allowing
/// an in-flight `cancel_capture` to abort dispatch before the command is sent.
pub struct DrainedCapture {
    pub owner_conn_id: u64,
    pub surface_id: String,
    pub trigger: TriggerSource,
    pub buffers: Vec<AudioFrame>,
    pub cancel_flag: Arc<AtomicBool>,
}

impl DrainedCapture {
    pub fn wipe(&mut self) {
        wipe_frames(&mut self.buffers);
        self.buffers.clear();
    }
}

impl Drop for DrainedCapture {
    fn drop(&mut self) {
        self.wipe();
    }
}

struct ActiveCapture {
    owner_conn_id: u64,
    surface_id: String,
    trigger: TriggerSource,
    started_at_ms: u64,
    buffers: Vec<AudioFrame>,
    cancel_flag: Arc<AtomicBool>,
}

impl ActiveCapture {
    fn wipe(&mut self) {
        wipe_frames(&mut self.buffers);
        self.buffers.clear();
    }
}

impl Drop for ActiveCapture {
    fn drop(&mut self) {
        self.wipe();
    }
}

/// Coordinates single-flight push-to-talk captures owned by a server-assigned Control API
/// connection ID, broadcasts non-sensitive mic/lifecycle events to all subscribers, routes
/// ephemeral previews strictly to the owning session, and feeds final transcripts through
/// `ofo-controller`'s normal intent pipeline (no voice shortcut).
pub struct VoiceController {
    has_controller: bool,
    clock: Arc<dyn ClockSource>,
    max_capture_duration_ms: u64,
    active: Option<ActiveCapture>,
    in_flight_cancel: Option<(u64, Arc<AtomicBool>)>,
    standby: StandbyState,
    public_tx: broadcast::Sender<VoiceControlEvent>,
    session_previews: HashMap<u64, mpsc::Sender<HeardDispatchedPreview>>,
}

impl VoiceController {
    /// Creates a new `VoiceController`.
    ///
    /// Target-only Nodes (`has_controller == false`) cannot open captures.
    pub fn new(has_controller: bool, clock: Arc<dyn ClockSource>) -> Self {
        let (public_tx, _) = broadcast::channel(64);
        Self {
            has_controller,
            clock,
            max_capture_duration_ms: MAX_CAPTURE_DURATION_MS,
            active: None,
            in_flight_cancel: None,
            standby: StandbyState::Active,
            public_tx,
            session_previews: HashMap::new(),
        }
    }

    /// Current warm-standby state.
    pub const fn standby_state(&self) -> StandbyState {
        self.standby
    }

    /// Pauses (`true`) or resumes (`false`) listening. Models stay loaded in RAM so resume is
    /// instant. Only blocks *new* captures; an active capture or in-flight transcription is never
    /// cancelled. Broadcasts [`VoiceControlEvent::Standby`] when the state changes.
    pub fn set_paused(&mut self, paused: bool) -> Result<(), VoiceSessionError> {
        if !self.has_controller {
            return Err(VoiceSessionError::ControllerRoleRequired);
        }
        let next = if paused {
            StandbyState::PausedWarm
        } else {
            StandbyState::Active
        };
        if self.standby != next {
            self.standby = next;
            self.emit_public(VoiceControlEvent::Standby { paused });
        }
        Ok(())
    }

    pub fn with_max_capture_duration_ms(mut self, max_ms: u64) -> Self {
        self.max_capture_duration_ms = max_ms;
        self
    }

    pub const fn has_controller(&self) -> bool {
        self.has_controller
    }

    pub fn is_mic_active(&self) -> bool {
        self.active.is_some()
    }

    /// Subscribes to non-sensitive `MicActive` and lifecycle events (visible to all UIs).
    pub fn subscribe_public(&self) -> broadcast::Receiver<VoiceControlEvent> {
        self.public_tx.subscribe()
    }

    /// Registers an isolated, ephemeral preview channel strictly for `conn_id`.
    pub fn register_session(&mut self, conn_id: u64) -> mpsc::Receiver<HeardDispatchedPreview> {
        let (tx, rx) = mpsc::channel(16);
        self.session_previews.insert(conn_id, tx);
        rx
    }

    /// Drops only the ephemeral preview channel for `conn_id` (for example when a UI surface
    /// unsubscribes or hot-restarts) without cancelling an active capture.
    pub fn unregister_session(&mut self, conn_id: u64) {
        self.session_previews.remove(&conn_id);
    }

    /// Returns `true` if an ephemeral preview channel is registered for `conn_id`.
    pub fn has_session(&self, conn_id: u64) -> bool {
        self.session_previews.contains_key(&conn_id)
    }

    /// Emits a public [`VoiceLifecycleEvent::WakeDetected`] notification (zero audio/text).
    pub fn emit_wake_detected(&self) {
        self.emit_public(VoiceControlEvent::Lifecycle(
            VoiceLifecycleEvent::WakeDetected,
        ));
    }

    fn emit_public(&self, event: VoiceControlEvent) {
        let _ = self.public_tx.send(event);
    }

    /// Proactively checks and expires an active capture that has reached
    /// `max_capture_duration_ms`—even when zero audio frames are arriving.
    ///
    /// Returns `true` if a capture was expired and its buffers wiped.
    pub fn check_timeout(&mut self) -> bool {
        let timed_out = if let Some(active) = &self.active {
            self.clock.now_ms().saturating_sub(active.started_at_ms) >= self.max_capture_duration_ms
        } else {
            false
        };
        if timed_out {
            if let Some(mut expired) = self.active.take() {
                expired.cancel_flag.store(true, Ordering::SeqCst);
                expired.wipe();
            }
            // Emit TimedOut directly instead of ListeningEnded so UIs never flash "Processing"
            // when buffered audio was wiped without running STT.
            self.emit_public(VoiceControlEvent::TimedOut);
            self.emit_public(VoiceControlEvent::Lifecycle(
                VoiceLifecycleEvent::Completed {
                    timing: VoiceTimingTelemetry::default(),
                    succeeded: false,
                },
            ));
            self.emit_public(VoiceControlEvent::MicActive { active: false });
        }
        timed_out
    }

    /// Checks whether a new capture may start right now (role gate, timeout sweep, single-flight)
    /// without marking the mic active or broadcasting `MicActive`.
    pub fn check_can_start(&mut self) -> Result<(), VoiceSessionError> {
        if !self.has_controller {
            return Err(VoiceSessionError::ControllerRoleRequired);
        }
        let _ = self.check_timeout();
        if self.standby != StandbyState::Active {
            return Err(VoiceSessionError::Paused);
        }
        if self.active.is_some() || self.in_flight_cancel.is_some() {
            return Err(VoiceSessionError::Busy);
        }
        Ok(())
    }

    /// Returns the owner `conn_id` if a `WakeWord` capture is currently active.
    pub fn active_wake_word_owner(&self) -> Option<u64> {
        self.active.as_ref().and_then(|a| {
            if a.trigger == TriggerSource::WakeWord {
                Some(a.owner_conn_id)
            } else {
                None
            }
        })
    }

    /// Starts a push-to-talk capture owned by server-assigned `conn_id` and scoped to `surface_id`.
    pub fn start_capture(
        &mut self,
        conn_id: u64,
        surface_id: impl Into<String>,
    ) -> Result<(), VoiceSessionError> {
        self.start_capture_with_trigger(conn_id, surface_id, TriggerSource::PushToTalk)
    }

    /// Starts a capture tagged with its [`TriggerSource`] (`PushToTalk` vs `WakeWord`).
    pub fn start_capture_with_trigger(
        &mut self,
        conn_id: u64,
        surface_id: impl Into<String>,
        trigger: TriggerSource,
    ) -> Result<(), VoiceSessionError> {
        if !self.has_controller {
            return Err(VoiceSessionError::ControllerRoleRequired);
        }

        let _ = self.check_timeout();

        if self.standby != StandbyState::Active {
            return Err(VoiceSessionError::Paused);
        }

        if self.active.is_some() || self.in_flight_cancel.is_some() {
            return Err(VoiceSessionError::Busy);
        }

        let started_at_ms = self.clock.now_ms();
        self.active = Some(ActiveCapture {
            owner_conn_id: conn_id,
            surface_id: surface_id.into(),
            trigger,
            started_at_ms,
            buffers: Vec::new(),
            cancel_flag: Arc::new(AtomicBool::new(false)),
        });
        self.emit_public(VoiceControlEvent::MicActive { active: true });
        Ok(())
    }

    /// Appends one in-process 16 kHz mono frame to the active capture.
    ///
    /// Never exposed over IPC: called only by the local microphone reader inside `ofod`
    /// or mobile in-process FFI. Wipes `frame` on any error or timeout.
    pub fn push_audio_frame(
        &mut self,
        conn_id: u64,
        mut frame: AudioFrame,
    ) -> Result<(), VoiceSessionError> {
        if !self.has_controller {
            frame.wipe();
            return Err(VoiceSessionError::ControllerRoleRequired);
        }
        if self.check_timeout() {
            frame.wipe();
            return Err(VoiceSessionError::CaptureTimedOut {
                max_ms: self.max_capture_duration_ms,
            });
        }
        let Some(active) = self.active.as_mut() else {
            frame.wipe();
            return Err(VoiceSessionError::NotActive);
        };
        if active.owner_conn_id != conn_id {
            frame.wipe();
            return Err(VoiceSessionError::NotOwner);
        }
        active.buffers.push(frame);
        Ok(())
    }

    /// Drains the active capture owned by `conn_id` so STT can run without holding the lock,
    /// while preserving `in_flight_cancel` so a `cancel_capture` arriving after `stop` but
    /// before dispatch aborts command execution.
    pub fn take_for_processing(
        &mut self,
        conn_id: u64,
    ) -> Result<DrainedCapture, VoiceSessionError> {
        if !self.has_controller {
            return Err(VoiceSessionError::ControllerRoleRequired);
        }
        if self.check_timeout() {
            return Err(VoiceSessionError::CaptureTimedOut {
                max_ms: self.max_capture_duration_ms,
            });
        }
        match self.active.as_ref() {
            None => return Err(VoiceSessionError::NotActive),
            Some(active) if active.owner_conn_id != conn_id => {
                return Err(VoiceSessionError::NotOwner);
            }
            Some(_) => {}
        }

        let mut capture = self.active.take().expect("checked active capture above");
        let buffers = std::mem::take(&mut capture.buffers);
        let cancel_flag = Arc::clone(&capture.cancel_flag);
        self.in_flight_cancel = Some((conn_id, Arc::clone(&cancel_flag)));
        self.emit_public(VoiceControlEvent::MicActive { active: false });

        Ok(DrainedCapture {
            owner_conn_id: conn_id,
            surface_id: capture.surface_id.clone(),
            trigger: capture.trigger,
            buffers,
            cancel_flag,
        })
    }

    /// Finalizes an in-flight capture after transcription/evaluation, checking `cancel_flag`
    /// right before emitting `Dispatched` or invoking `on_dispatch`.
    #[allow(clippy::too_many_arguments)]
    pub fn finish_processing(
        &mut self,
        drained: &mut DrainedCapture,
        utterance: Option<UtteranceResult>,
        intent_pipeline: &IntentPipeline,
        sessions: &mut SessionManager,
        directory: &PeerDirectory,
        min_tier2_confidence: f32,
        mut on_dispatch: impl FnMut(&PipelineOutput),
    ) -> VoiceStopResult {
        drained.wipe();
        self.in_flight_cancel = None;

        if drained.cancel_flag.load(Ordering::SeqCst) {
            self.emit_public(VoiceControlEvent::Lifecycle(
                VoiceLifecycleEvent::Completed {
                    timing: VoiceTimingTelemetry::default(),
                    succeeded: false,
                },
            ));
            return VoiceStopResult {
                utterance: None,
                pipeline_output: None,
                hypothesis_gate: None,
                speaker_gate: None,
                cancelled: true,
            };
        }

        let Some(utt) = utterance else {
            self.emit_public(VoiceControlEvent::Lifecycle(
                VoiceLifecycleEvent::Completed {
                    timing: VoiceTimingTelemetry::default(),
                    succeeded: false,
                },
            ));
            return VoiceStopResult {
                utterance: None,
                pipeline_output: None,
                hypothesis_gate: None,
                speaker_gate: None,
                cancelled: false,
            };
        };

        let heard_text = utt
            .hypotheses
            .first()
            .map(|h| h.text.clone())
            .unwrap_or_default();
        let top_confidence = utt.hypotheses.first().and_then(|h| h.confidence);
        let texts: Vec<String> = utt.hypotheses.iter().map(|h| h.text.clone()).collect();

        // Feed transcripts directly into ofo-controller's normal intent pipeline (no shortcut).
        let input = PipelineInput::from_hypotheses(texts).with_origin(pb::Origin::Voice);
        let surface = UiSurfaceId::custom(drained.surface_id.clone());
        let output = intent_pipeline.evaluate(&surface, sessions, directory, &input);

        let is_cancel = matches!(output.outcome, PipelineOutcome::Cancel { .. });
        let target_tier = output
            .trace
            .tier_preview
            .as_ref()
            .map(|tp| tp.tier)
            .unwrap_or(Tier::Read);

        let is_exact_match = matches!(
            output.outcome,
            PipelineOutcome::Ready(_) | PipelineOutcome::NeedsConfirmation { .. }
        );
        let hypothesis_gate = evaluate_hypothesis_gate(
            target_tier,
            top_confidence,
            min_tier2_confidence,
            is_exact_match,
        );
        let speaker_gate = evaluate_speaker_gate(
            target_tier,
            is_cancel,
            utt.speaker_match,
            drained.trigger,
            None,
        );

        // Final cancellation check immediately prior to dispatch.
        if drained.cancel_flag.load(Ordering::SeqCst) {
            self.emit_public(VoiceControlEvent::Lifecycle(
                VoiceLifecycleEvent::Completed {
                    timing: utt.timing,
                    succeeded: false,
                },
            ));
            return VoiceStopResult {
                utterance: Some(utt),
                pipeline_output: None,
                hypothesis_gate: Some(hypothesis_gate),
                speaker_gate: Some(speaker_gate),
                cancelled: true,
            };
        }

        let succeeded = matches!(
            output.outcome,
            PipelineOutcome::Ready(_)
                | PipelineOutcome::NeedsConfirmation { .. }
                | PipelineOutcome::Cancel { .. }
        ) && hypothesis_gate != HypothesisGateDecision::Refuse
            && !matches!(speaker_gate, SpeakerGateDecision::Refuse { .. });

        if succeeded {
            on_dispatch(&output);
            self.emit_public(VoiceControlEvent::Lifecycle(
                VoiceLifecycleEvent::Dispatched { target_tier },
            ));
        }

        self.emit_public(VoiceControlEvent::Lifecycle(
            VoiceLifecycleEvent::Completed {
                timing: utt.timing,
                succeeded,
            },
        ));

        let (challenge_id, challenge_tier) = match &output.outcome {
            PipelineOutcome::NeedsConfirmation { challenge_id, .. } => {
                let mut hex_id = String::with_capacity(challenge_id.len() * 2);
                for b in challenge_id {
                    use std::fmt::Write;
                    let _ = write!(&mut hex_id, "{b:02x}");
                }
                (Some(hex_id), Some(target_tier.as_u8()))
            }
            _ => (None, Some(target_tier.as_u8())),
        };

        // Ephemeral preview goes strictly to the session that started the capture.
        if let Some(tx) = self.session_previews.get(&drained.owner_conn_id) {
            let dispatched_message = format_preview_message(&output.outcome, &output.message);
            let _ = tx.try_send(HeardDispatchedPreview {
                surface_id: drained.surface_id.clone(),
                heard_text,
                dispatched_message,
                confidence: top_confidence,
                hypothesis_gate: Some(hypothesis_gate),
                speaker_gate: Some(speaker_gate),
                challenge_id,
                otp_required: false,
                tier: challenge_tier,
            });
        }

        VoiceStopResult {
            utterance: Some(utt),
            pipeline_output: Some(output),
            hypothesis_gate: Some(hypothesis_gate),
            speaker_gate: Some(speaker_gate),
            cancelled: false,
        }
    }

    /// Sends a follow-up preview, after dispatch, to the session that started the capture.
    pub fn publish_outcome(&self, conn_id: u64, preview: HeardDispatchedPreview) {
        if let Some(tx) = self.session_previews.get(&conn_id) {
            let _ = tx.try_send(preview);
        }
    }

    /// Convenience synchronous wrapper around [`take_for_processing`] +
    /// [`VoicePipeline::process_utterance`] + [`finish_processing`].
    #[allow(clippy::too_many_arguments)]
    pub fn stop_capture<D, V, K, S, E>(
        &mut self,
        conn_id: u64,
        voice_pipeline: &mut VoicePipeline<D, V, K, S, E>,
        intent_pipeline: &IntentPipeline,
        sessions: &mut SessionManager,
        directory: &PeerDirectory,
        enrolled_speaker: Option<&SpeakerEmbedding>,
        min_tier2_confidence: f32,
    ) -> Result<VoiceStopResult, VoiceSessionError>
    where
        D: FrameDenoiser,
        V: VoiceActivityDetector,
        K: KeywordSpotter,
        S: StreamingStt,
        E: SpeakerVerifier,
    {
        let mut drained = self.take_for_processing(conn_id)?;
        let process_res =
            voice_pipeline.process_utterance(&mut drained.buffers, enrolled_speaker, &mut |ev| {
                self.emit_public(VoiceControlEvent::Lifecycle(ev));
            });
        drained.wipe();

        let utterance = match process_res {
            Ok(u) => u,
            Err(err) => {
                self.in_flight_cancel = None;
                self.emit_public(VoiceControlEvent::Lifecycle(
                    VoiceLifecycleEvent::Completed {
                        timing: VoiceTimingTelemetry::default(),
                        succeeded: false,
                    },
                ));
                return Err(VoiceSessionError::Pipeline(err));
            }
        };

        Ok(self.finish_processing(
            &mut drained,
            utterance,
            intent_pipeline,
            sessions,
            directory,
            min_tier2_confidence,
            |_| {},
        ))
    }

    /// Cancels either an active capture or an in-flight post-stop/pre-dispatch capture owned
    /// by `conn_id`, immediately wiping any audio buffers and preventing dispatch.
    pub fn cancel_capture(&mut self, conn_id: u64) -> Result<(), VoiceSessionError> {
        if !self.has_controller {
            return Err(VoiceSessionError::ControllerRoleRequired);
        }

        if let Some((in_flight_owner, flag)) = &self.in_flight_cancel {
            if *in_flight_owner != conn_id {
                return Err(VoiceSessionError::NotOwner);
            }
            flag.store(true, Ordering::SeqCst);
            return Ok(());
        }

        match self.active.as_ref() {
            None => return Err(VoiceSessionError::NotActive),
            Some(active) if active.owner_conn_id != conn_id => {
                return Err(VoiceSessionError::NotOwner);
            }
            Some(_) => {}
        }
        if let Some(mut capture) = self.active.take() {
            capture.cancel_flag.store(true, Ordering::SeqCst);
            capture.wipe();
        }
        self.emit_public(VoiceControlEvent::Lifecycle(
            VoiceLifecycleEvent::ListeningEnded {
                timing: VoiceTimingTelemetry::default(),
            },
        ));
        self.emit_public(VoiceControlEvent::Lifecycle(
            VoiceLifecycleEvent::Completed {
                timing: VoiceTimingTelemetry::default(),
                succeeded: false,
            },
        ));
        self.emit_public(VoiceControlEvent::MicActive { active: false });
        Ok(())
    }

    /// Cleans up when a Control API connection closes: removes its preview channel and,
    /// if it owned the active or in-flight capture, cancels it and zeroes all audio buffers.
    pub fn on_connection_closed(&mut self, conn_id: u64) {
        self.session_previews.remove(&conn_id);

        if let Some((in_flight_owner, flag)) = &self.in_flight_cancel
            && *in_flight_owner == conn_id
        {
            flag.store(true, Ordering::SeqCst);
        }

        let owns_active = self
            .active
            .as_ref()
            .is_some_and(|a| a.owner_conn_id == conn_id);
        if owns_active {
            if let Some(mut capture) = self.active.take() {
                capture.cancel_flag.store(true, Ordering::SeqCst);
                capture.wipe();
            }
            self.emit_public(VoiceControlEvent::Lifecycle(
                VoiceLifecycleEvent::ListeningEnded {
                    timing: VoiceTimingTelemetry::default(),
                },
            ));
            self.emit_public(VoiceControlEvent::Lifecycle(
                VoiceLifecycleEvent::Completed {
                    timing: VoiceTimingTelemetry::default(),
                    succeeded: false,
                },
            ));
            self.emit_public(VoiceControlEvent::MicActive { active: false });
        }
    }
}
