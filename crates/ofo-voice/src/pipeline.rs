//! End-to-end RAM-only voice pipeline with denoiser, VAD, pre-roll rolling buffer,
//! warm standby, KWS, 1–3 hypothesis STT, and speaker verification.
//!
//! `Zeroizing` guarantees cover Ofo-owned Rust buffers only; internal copies inside
//! native libraries (such as `sherpa-onnx`) are outside Rust's control.

use std::collections::VecDeque;
use std::fmt;
use std::time::Instant;

use crate::audio::{AudioFrame, VoicePipelineError, ensure_controller_role, wipe_frames};
use crate::speaker::{SpeakerEmbedding, SpeakerMatchOutcome, TriggerSource};
use crate::telemetry::{VoiceLifecycleEvent, VoiceTimingTelemetry};

/// Maximum number of STT hypotheses returned to `ofo-controller`.
pub const MAX_STT_HYPOTHESES: usize = 3;

/// Default trailing silence duration after speech that automatically ends capture (1.8 seconds).
pub const END_OF_SPEECH_SILENCE_MS: u64 = 1_800;

/// Sample-counted end-of-speech silence tracker.
///
/// Only starts counting silence **after** at least one speech frame has been observed, so
/// pausing before speaking never terminates capture prematurely.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EndOfSpeechTracker {
    silence_limit_samples: u64,
    saw_speech: bool,
    trailing_silence_samples: u64,
}

impl EndOfSpeechTracker {
    pub fn new(max_silence_ms: u64, sample_rate_hz: u32) -> Self {
        let silence_limit_samples =
            max_silence_ms.saturating_mul(u64::from(sample_rate_hz)) / 1_000;
        Self {
            silence_limit_samples,
            saw_speech: false,
            trailing_silence_samples: 0,
        }
    }

    pub fn with_default_silence() -> Self {
        Self::new(END_OF_SPEECH_SILENCE_MS, crate::audio::SAMPLE_RATE_HZ)
    }

    pub const fn saw_speech(&self) -> bool {
        self.saw_speech
    }

    /// Marks that speech occurred without resetting trailing silence (e.g., when a VAD emits a
    /// completed segment after its own `min_silence_duration`).
    pub fn mark_saw_speech(&mut self) {
        self.saw_speech = true;
    }

    pub fn reset(&mut self) {
        self.saw_speech = false;
        self.trailing_silence_samples = 0;
    }

    /// Feeds one VAD classification for `sample_count` mono samples.
    ///
    /// Returns `true` once continuous post-speech silence reaches the configured threshold.
    pub fn observe(&mut self, is_speech: bool, sample_count: usize) -> bool {
        if is_speech {
            self.saw_speech = true;
            self.trailing_silence_samples = 0;
            return false;
        }
        if !self.saw_speech {
            return false;
        }
        self.trailing_silence_samples = self
            .trailing_silence_samples
            .saturating_add(sample_count as u64);
        self.trailing_silence_samples >= self.silence_limit_samples
    }
}

/// Activation mode for the Controller microphone pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ListeningMode {
    /// Default mode: user initiates capture explicitly.
    #[default]
    PushToTalk,
    /// Opt-in wake-word mode (`"Ofo, listen"` or calibrated custom phrase).
    WakeWord,
}

/// Runtime listening state supporting warm `"Pause Listening"` standby.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StandbyState {
    #[default]
    Active,
    /// Pauses trigger processing while keeping loaded models in RAM for sub-1.5 s resume.
    PausedWarm,
    Stopped,
}

/// One ranked STT hypothesis. Its `Debug` impl redacts `text` so transcripts never leak to logs.
///
/// `confidence` is `None` when the STT backend does not expose a score (for example,
/// `sherpa-onnx`'s `OnlineRecognizer` JSON result). Callers must treat `None` as unknown—
/// never as `1.0`.
#[derive(Clone, PartialEq)]
pub struct SttHypothesis {
    pub text: String,
    pub confidence: Option<f32>,
}

impl fmt::Debug for SttHypothesis {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SttHypothesis")
            .field("text", &"[redacted]")
            .field("confidence", &self.confidence)
            .finish()
    }
}

/// Confidence/match gate result for a parsed STT hypothesis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HypothesisGateDecision {
    Pass,
    RequireConfirmation,
    Refuse,
}

/// Evaluates whether an STT hypothesis may proceed for `tier`.
///
/// Missing confidence (`None`) is treated as unknown—never as `1.0`.
/// For Tier 2 (`Disruptive`) and above:
/// - Non-exact matches are always refused.
/// - Exact matches with unknown or below-threshold confidence require explicit confirmation.
pub fn evaluate_hypothesis_gate(
    tier: ofo_catalog::Tier,
    confidence: Option<f32>,
    min_confidence: f32,
    is_exact_match: bool,
) -> HypothesisGateDecision {
    if tier >= ofo_catalog::Tier::Disruptive {
        if !is_exact_match {
            return HypothesisGateDecision::Refuse;
        }
        return match confidence {
            Some(c) if c.is_finite() && c >= min_confidence => HypothesisGateDecision::Pass,
            Some(_) | None => HypothesisGateDecision::RequireConfirmation,
        };
    }
    HypothesisGateDecision::Pass
}

/// Output of one processed utterance after all Ofo-owned audio buffers have been wiped.
#[derive(Debug, Clone, PartialEq)]
pub struct UtteranceResult {
    /// 1 to 3 ranked hypotheses (Tier 2+ commands still require an exact match downstream).
    pub hypotheses: Vec<SttHypothesis>,
    pub speaker_match: SpeakerMatchOutcome,
    pub trigger_source: TriggerSource,
    pub timing: VoiceTimingTelemetry,
}

/// Short rolling pre-roll buffer preserving speech onset frames before VAD triggers.
///
/// Evicted frames and all retained frames are wiped immediately on flush, pause, stop, or drop.
pub struct PreRollBuffer {
    max_frames: usize,
    frames: VecDeque<AudioFrame>,
}

impl PreRollBuffer {
    pub fn new(max_frames: usize) -> Self {
        Self {
            max_frames,
            frames: VecDeque::with_capacity(max_frames),
        }
    }

    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// Pushes a frame into the rolling window, wiping the oldest frame if at capacity.
    pub fn push(&mut self, frame: AudioFrame) {
        if self.max_frames == 0 {
            let mut doomed = frame;
            doomed.wipe();
            return;
        }
        while self.frames.len() >= self.max_frames {
            if let Some(mut evicted) = self.frames.pop_front() {
                evicted.wipe();
            }
        }
        self.frames.push_back(frame);
    }

    /// Drains retained pre-roll frames in chronological order for prepending to an utterance.
    pub fn drain_all(&mut self) -> Vec<AudioFrame> {
        self.frames.drain(..).collect()
    }

    /// Drains all retained frames for speaker verification (`full_speaker`) and clones only
    /// the trailing `stt_tail_frames` frames for STT (to avoid prepending the wake phrase
    /// into command transcription), wiping internal storage immediately.
    pub fn drain_split(&mut self, stt_tail_frames: usize) -> (Vec<AudioFrame>, Vec<AudioFrame>) {
        let all: Vec<AudioFrame> = self.frames.drain(..).collect();
        let tail_start = all.len().saturating_sub(stt_tail_frames);
        let mut stt_tail = Vec::with_capacity(all.len() - tail_start);
        for frame in &all[tail_start..] {
            if let Ok(cloned) = AudioFrame::from_f32(
                frame.samples().to_vec(),
                frame.sample_rate_hz(),
                frame.channels(),
            ) {
                stt_tail.push(cloned);
            }
        }
        (all, stt_tail)
    }

    /// Immediately wipes all retained pre-roll frames.
    pub fn wipe(&mut self) {
        for frame in self.frames.iter_mut() {
            frame.wipe();
        }
        self.frames.clear();
    }
}

impl Drop for PreRollBuffer {
    fn drop(&mut self) {
        self.wipe();
    }
}

/// Frame-level denoiser (e.g., RNNoise / DeepFilterNet) executed ahead of VAD.
///
/// Any model files loaded by a denoiser implementation must pass `verify_model_dir` first.
pub trait FrameDenoiser {
    fn denoise(&mut self, frame: &mut AudioFrame) -> Result<(), VoicePipelineError>;
}

/// Voice-activity detector operating on denoised 16 kHz mono frames.
///
/// Any model files loaded by a VAD implementation (e.g. Silero VAD) must pass
/// `verify_model_dir` first.
pub trait VoiceActivityDetector {
    fn is_speech(&mut self, frame: &AudioFrame) -> Result<bool, VoicePipelineError>;
}

/// Opt-in keyword spotter (`kws-zipformer-gigaspeech-3.3m`).
pub trait KeywordSpotter {
    fn detect(&mut self, frame: &AudioFrame) -> Result<bool, VoicePipelineError>;
}

/// Streaming speech-to-text backend (`stt-zipformer-en-2023-06-26` + `bpe.vocab` hotwords).
///
/// Implementations may return 1 to 3 hypotheses (streaming models often emit a single final
/// hypothesis); Tier 2+ commands must still match an exact grammar rule in `ofo-controller`.
pub trait StreamingStt {
    fn transcribe(
        &mut self,
        frames: &[AudioFrame],
    ) -> Result<Vec<SttHypothesis>, VoicePipelineError>;
}

/// Speaker-verification embedding extractor (`sv-campplus-en-voxceleb`).
pub trait SpeakerVerifier {
    fn extract_embedding(
        &mut self,
        frames: &[AudioFrame],
    ) -> Result<SpeakerEmbedding, VoicePipelineError>;
}

/// RAM-only voice pipeline coordinating denoising, VAD, pre-roll retention, warm standby,
/// KWS, 1–3 hypothesis STT, speaker verification, and timing-only lifecycle events.
pub struct VoicePipeline<D, V, K, S, E> {
    denoiser: D,
    vad: V,
    kws: K,
    stt: S,
    speaker: E,
    pre_roll: PreRollBuffer,
    listening_mode: ListeningMode,
    standby_state: StandbyState,
    speaker_threshold: f32,
}

impl<D, V, K, S, E> VoicePipeline<D, V, K, S, E>
where
    D: FrameDenoiser,
    V: VoiceActivityDetector,
    K: KeywordSpotter,
    S: StreamingStt,
    E: SpeakerVerifier,
{
    /// Constructs a new `VoicePipeline`.
    ///
    /// Fails closed when `has_controller` is `false` so target-only Nodes never load
    /// audio capture or voice models.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        has_controller: bool,
        denoiser: D,
        vad: V,
        kws: K,
        stt: S,
        speaker: E,
        speaker_threshold: f32,
    ) -> Result<Self, VoicePipelineError> {
        ensure_controller_role(has_controller)?;
        Ok(Self {
            denoiser,
            vad,
            kws,
            stt,
            speaker,
            pre_roll: PreRollBuffer::new(4),
            listening_mode: ListeningMode::PushToTalk,
            standby_state: StandbyState::Active,
            speaker_threshold,
        })
    }

    /// Configures the maximum number of pre-roll frames retained before speech onset.
    pub fn with_pre_roll_frames(mut self, max_frames: usize) -> Self {
        self.pre_roll.wipe();
        self.pre_roll = PreRollBuffer::new(max_frames);
        self
    }

    pub fn pre_roll_len(&self) -> usize {
        self.pre_roll.len()
    }

    pub const fn listening_mode(&self) -> ListeningMode {
        self.listening_mode
    }

    pub fn set_listening_mode(&mut self, mode: ListeningMode) {
        self.listening_mode = mode;
    }

    pub const fn standby_state(&self) -> StandbyState {
        self.standby_state
    }

    /// Pushes a pre-speech frame into the short rolling pre-roll buffer so utterance onset
    /// is not clipped when VAD fires. If paused/stopped, the frame is wiped immediately.
    pub fn push_pre_roll(&mut self, mut frame: AudioFrame) {
        if self.standby_state != StandbyState::Active {
            frame.wipe();
            return;
        }
        self.pre_roll.push(frame);
    }

    /// Pauses trigger processing while keeping models loaded in RAM for instant resume,
    /// and wipes any buffered pre-roll audio.
    pub fn pause_listening(&mut self) {
        self.pre_roll.wipe();
        self.standby_state = StandbyState::PausedWarm;
    }

    /// Resumes trigger processing immediately from warm standby without reloading models.
    pub fn resume_listening(&mut self) {
        self.standby_state = StandbyState::Active;
    }

    /// Stops listening completely and wipes any buffered pre-roll audio.
    pub fn stop(&mut self) {
        self.pre_roll.wipe();
        self.standby_state = StandbyState::Stopped;
    }

    /// Processes one buffered utterance in RAM (prepending any retained pre-roll frames so
    /// speech onset is preserved), emits timing-only lifecycle events, and unconditionally
    /// wipes all Ofo-owned audio frames (caller + pre-roll) before returning.
    pub fn process_utterance(
        &mut self,
        frames: &mut [AudioFrame],
        enrolled_speaker: Option<&SpeakerEmbedding>,
        on_event: &mut impl FnMut(VoiceLifecycleEvent),
    ) -> Result<Option<UtteranceResult>, VoicePipelineError> {
        let mut combined = self.pre_roll.drain_all();
        let result =
            self.process_utterance_inner(frames, &mut combined, enrolled_speaker, on_event);
        wipe_frames(&mut combined);
        wipe_frames(frames);
        self.pre_roll.wipe();
        result
    }

    fn process_utterance_inner(
        &mut self,
        frames: &mut [AudioFrame],
        pre_roll_frames: &mut [AudioFrame],
        enrolled_speaker: Option<&SpeakerEmbedding>,
        on_event: &mut impl FnMut(VoiceLifecycleEvent),
    ) -> Result<Option<UtteranceResult>, VoicePipelineError> {
        if self.standby_state != StandbyState::Active || frames.is_empty() {
            return Ok(None);
        }

        let trigger_source = match self.listening_mode {
            ListeningMode::PushToTalk => TriggerSource::PushToTalk,
            ListeningMode::WakeWord => {
                let mut wake_hit = false;
                for frame in frames.iter_mut() {
                    self.denoiser.denoise(frame)?;
                    if self.kws.detect(frame)? {
                        wake_hit = true;
                        break;
                    }
                }
                if !wake_hit {
                    return Ok(None);
                }
                on_event(VoiceLifecycleEvent::WakeDetected);
                TriggerSource::WakeWord
            }
        };

        on_event(VoiceLifecycleEvent::ListeningStarted);

        let vad_start = Instant::now();
        let mut speech_frames = 0usize;
        for frame in frames.iter_mut() {
            if trigger_source == TriggerSource::PushToTalk {
                self.denoiser.denoise(frame)?;
            }
            if self.vad.is_speech(frame)? {
                speech_frames += 1;
            }
        }
        let vad_ms = vad_start.elapsed().as_millis() as u64;

        if speech_frames == 0 {
            let timing = VoiceTimingTelemetry {
                vad_ms,
                stt_ms: 0,
                noise_rtt_ms: None,
                exec_ms: None,
            };
            on_event(VoiceLifecycleEvent::ListeningEnded { timing });
            return Ok(None);
        }

        // Build utterance slice: pre-roll frames first, then speech frames.
        let mut stt_input = Vec::with_capacity(pre_roll_frames.len() + frames.len());
        for frame in pre_roll_frames.iter() {
            stt_input.push(AudioFrame::from_f32(
                frame.samples().to_vec(),
                frame.sample_rate_hz(),
                frame.channels(),
            )?);
        }
        for frame in frames.iter() {
            stt_input.push(AudioFrame::from_f32(
                frame.samples().to_vec(),
                frame.sample_rate_hz(),
                frame.channels(),
            )?);
        }

        let stt_start = Instant::now();
        let transcribe_res = self.stt.transcribe(&stt_input);
        let speaker_res = match (&transcribe_res, enrolled_speaker) {
            (Ok(_), Some(enrolled)) => {
                self.speaker.extract_embedding(&stt_input).map(|candidate| {
                    let similarity = enrolled.cosine_similarity(&candidate);
                    SpeakerMatchOutcome::from_similarity(similarity, self.speaker_threshold)
                })
            }
            (Ok(_), None) => Ok(SpeakerMatchOutcome::NotEnrolled),
            (Err(_), _) => Ok(SpeakerMatchOutcome::NotEnrolled),
        };
        wipe_frames(&mut stt_input);

        let mut hypotheses = transcribe_res?;
        hypotheses.sort_by(|a, b| match (a.confidence, b.confidence) {
            (Some(ca), Some(cb)) => cb.total_cmp(&ca),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        });
        hypotheses.truncate(MAX_STT_HYPOTHESES);
        let stt_ms = stt_start.elapsed().as_millis() as u64;

        let speaker_match = speaker_res?;

        let timing = VoiceTimingTelemetry {
            vad_ms,
            stt_ms,
            noise_rtt_ms: None,
            exec_ms: None,
        };
        on_event(VoiceLifecycleEvent::ListeningEnded { timing });

        let top_confidence = hypotheses.first().and_then(|h| h.confidence);
        on_event(VoiceLifecycleEvent::Parsed {
            hypothesis_count: hypotheses.len(),
            top_confidence,
        });

        Ok(Some(UtteranceResult {
            hypotheses,
            speaker_match,
            trigger_source,
            timing,
        }))
    }
}
