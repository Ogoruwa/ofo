//! `ofo-voice`: RAM-only voice pipeline, verified offline model pack loader, wake-word
//! validation/calibration, speaker verification policy, and timing-only telemetry.
//!
//! `Zeroizing` guarantees cover Ofo-owned Rust buffers; internal copies inside native
//! libraries (such as `sherpa-onnx`) are outside Rust's control.

pub mod audio;
#[cfg(feature = "cpal-host")]
pub mod cpal_host;
pub mod generated;
pub mod manifest;
pub mod models;
pub mod pipeline;
pub mod ring;
#[cfg(feature = "sherpa-onnx")]
pub mod sherpa;
pub mod speaker;
pub mod telemetry;
pub mod wake;

pub use audio::{
    AudioFrame, MONO_CHANNELS, SAMPLE_RATE_HZ, VoicePipelineError, ensure_controller_role,
    wipe_frames,
};
pub use manifest::{
    DEFAULT_MODELS, ModelFileSpec, ModelSpec, RedistributionStatus, VoicePackError,
    blake3_file_hex, check_release_redistribution, verify_model_dir,
};
pub use models::{
    DEFAULT_HOTWORD_SCORE, DEFAULT_MAX_ACTIVE_PATHS, DEFAULT_NUM_THREADS,
    DEFAULT_SPEAKER_MATCH_THRESHOLD, ExecutionProvider, KWS_MODEL_ID, KwsModelConfig, STT_MODEL_ID,
    SV_MODEL_ID, SpeakerModelConfig, SttModelConfig, VAD_MODEL_ID, VadModelConfig,
    VerifiedVoicePack, VoicePackFeatures, compile_hotwords, recommended_num_threads,
    resolve_num_threads, verify_additional_model,
};
pub use pipeline::{
    END_OF_SPEECH_SILENCE_MS, EndOfSpeechTracker, FrameDenoiser, HypothesisGateDecision,
    KeywordSpotter, ListeningMode, MAX_STT_HYPOTHESES, PreRollBuffer, SpeakerVerifier,
    StandbyState, StreamingStt, SttHypothesis, UtteranceResult, VoiceActivityDetector,
    VoicePipeline, evaluate_hypothesis_gate,
};
pub use ring::{AudioRingConsumer, AudioRingProducer, ZeroedSample, audio_ring};
#[cfg(feature = "sherpa-onnx")]
pub use sherpa::{SherpaSileroVad, SherpaStreamingStt, SttKeywordSpotter};
pub use speaker::{
    ConfirmationChannel, SpeakerEmbedding, SpeakerGateDecision, SpeakerMatchOutcome, TriggerSource,
    evaluate_local_halt, evaluate_speaker_gate,
};
pub use telemetry::{VoiceLifecycleEvent, VoiceTimingTelemetry};
pub use wake::{
    CalibratedWakePhrase, DEFAULT_WAKE_PHRASE, KwsMonitor, REQUIRED_CALIBRATION_TAKES,
    WakePhraseCalibrator, WakePhraseConfig, WakeWordWarning, validate_wake_phrase,
};
