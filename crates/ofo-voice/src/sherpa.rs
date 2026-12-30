//! Upstream `k2-fsa` `sherpa-onnx` (`v2.0.4`) streaming STT adapter.
//!
//! Links statically on Linux and shared on Android via `SHERPA_ONNX_LIB_DIR`.
//! `Zeroizing` wipes Ofo-owned Rust buffers only; internal allocations inside the
//! native C/C++ `sherpa-onnx` / ONNX Runtime libraries are outside Rust's control.

use sherpa_onnx::{
    OnlineRecognizer, OnlineRecognizerConfig, SileroVadModelConfig,
    VadModelConfig as SherpaVadModelConfig, VoiceActivityDetector as SherpaVad,
};

use crate::audio::{AudioFrame, SAMPLE_RATE_HZ, VoicePipelineError, ensure_controller_role};
use crate::models::{SttModelConfig, VadModelConfig, compile_hotwords};
use crate::pipeline::{KeywordSpotter, StreamingStt, SttHypothesis, VoiceActivityDetector};
use crate::wake::DEFAULT_WAKE_PHRASE;

/// Trailing silence fed before `input_finished()` so streaming Zipformer flushes the final word.
const TAIL_PADDING_SAMPLES: usize = (SAMPLE_RATE_HZ as usize) / 2;

/// Push-to-talk streaming speech recognizer backed by `sherpa-onnx` `OnlineRecognizer`.
pub struct SherpaStreamingStt {
    recognizer: OnlineRecognizer,
    hotwords: Option<String>,
}

impl SherpaStreamingStt {
    /// Creates a recognizer from a BLAKE3-verified [`SttModelConfig`] (obtained only via
    /// [`crate::VerifiedVoicePack::load`]).
    ///
    /// Fails closed when `has_controller` is `false`.
    pub fn from_verified(
        has_controller: bool,
        cfg: &SttModelConfig,
        hotwords: Option<String>,
    ) -> Result<Self, VoicePipelineError> {
        ensure_controller_role(has_controller)?;

        let mut config = OnlineRecognizerConfig::default();
        config.feat_config.sample_rate = SAMPLE_RATE_HZ as i32;
        config.feat_config.feature_dim = 80;
        config.model_config.transducer.encoder = Some(path_to_string(&cfg.encoder));
        config.model_config.transducer.decoder = Some(path_to_string(&cfg.decoder));
        config.model_config.transducer.joiner = Some(path_to_string(&cfg.joiner));
        config.model_config.tokens = Some(path_to_string(&cfg.tokens));
        config.model_config.modeling_unit = Some("bpe".to_owned());
        config.model_config.bpe_vocab = Some(path_to_string(&cfg.bpe_vocab));
        config.model_config.provider = Some(cfg.provider.sherpa_provider_name().to_owned());
        config.model_config.num_threads = cfg.num_threads as i32;
        config.model_config.debug = false;

        config.decoding_method = Some(cfg.decoding_method.to_owned());
        config.max_active_paths = cfg.max_active_paths as i32;
        config.enable_endpoint = true;
        config.hotwords_score = cfg.hotwords_score;

        let trimmed_hotwords = hotwords
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        if let Some(hw) = &trimmed_hotwords {
            config.hotwords_buf = Some(hw.as_bytes().to_vec());
        }

        let recognizer =
            OnlineRecognizer::create(&config).ok_or_else(|| VoicePipelineError::Backend {
                stage: "stt",
                message: "failed to create sherpa-onnx OnlineRecognizer".to_owned(),
            })?;

        Ok(Self {
            recognizer,
            hotwords: trimmed_hotwords,
        })
    }

    /// Replaces per-utterance hotwords (compiled via [`crate::compile_hotwords`]).
    pub fn set_hotwords(&mut self, hotwords: Option<String>) {
        self.hotwords = hotwords
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
    }
}

impl StreamingStt for SherpaStreamingStt {
    fn transcribe(
        &mut self,
        frames: &[AudioFrame],
    ) -> Result<Vec<SttHypothesis>, VoicePipelineError> {
        let stream = match &self.hotwords {
            Some(hw) => self.recognizer.create_stream_with_hotwords(hw),
            None => self.recognizer.create_stream(),
        };

        for frame in frames {
            if !frame.is_empty() {
                stream.accept_waveform(frame.sample_rate_hz() as i32, frame.samples());
            }
        }

        // Flush trailing Zipformer context cleanly.
        let tail = [0.0f32; TAIL_PADDING_SAMPLES];
        stream.accept_waveform(SAMPLE_RATE_HZ as i32, &tail);
        stream.input_finished();

        while self.recognizer.is_ready(&stream) {
            self.recognizer.decode(&stream);
        }

        let Some(result) = self.recognizer.get_result(&stream) else {
            return Ok(Vec::new());
        };
        let text = result.text.trim().to_owned();
        if text.is_empty() {
            return Ok(Vec::new());
        }

        // Note: sherpa-onnx v2.0.4 OnlineRecognizer JSON result exposes text/tokens/timestamps/is_final
        // without a per-hypothesis confidence score or N-best list, so confidence is `None` (unknown).
        Ok(vec![SttHypothesis {
            text,
            confidence: None,
        }])
    }
}

/// Voice activity detector backed by `sherpa-onnx` Silero VAD (`silero-vad`).
pub struct SherpaSileroVad {
    detector: SherpaVad,
}

impl SherpaSileroVad {
    /// Creates a Silero VAD detector from a BLAKE3-verified [`VadModelConfig`] (obtained only
    /// via [`crate::VerifiedVoicePack::load`]).
    ///
    /// Fails closed when `has_controller` is `false`.
    pub fn from_verified(
        has_controller: bool,
        cfg: &VadModelConfig,
    ) -> Result<Self, VoicePipelineError> {
        ensure_controller_role(has_controller)?;

        let sherpa_cfg = SherpaVadModelConfig {
            silero_vad: SileroVadModelConfig {
                model: Some(path_to_string(&cfg.model)),
                threshold: cfg.threshold,
                min_silence_duration: cfg.min_silence_duration,
                min_speech_duration: cfg.min_speech_duration,
                window_size: cfg.window_size,
                max_speech_duration: cfg.max_speech_duration,
            },
            sample_rate: SAMPLE_RATE_HZ as i32,
            num_threads: cfg.num_threads as i32,
            provider: Some(cfg.provider.sherpa_provider_name().to_owned()),
            debug: false,
            ..Default::default()
        };

        let detector =
            SherpaVad::create(&sherpa_cfg, cfg.max_speech_duration).ok_or_else(|| {
                VoicePipelineError::Backend {
                    stage: "vad",
                    message: "failed to create sherpa-onnx Silero VAD".to_owned(),
                }
            })?;

        Ok(Self { detector })
    }

    /// Resets internal Silero VAD state and drops any queued speech segments.
    pub fn reset(&mut self) {
        self.detector.clear();
        self.detector.reset();
    }

    /// Feeds `frame` into Silero VAD and returns `(speaking_now, segment_finished)`.
    ///
    /// Drains any completed segments so Silero's queue never resets an end-of-speech silence
    /// timer when a segment finishes emitting after `min_silence_duration`.
    pub fn poll_speech(&mut self, frame: &AudioFrame) -> (bool, bool) {
        if frame.is_empty() {
            return (false, false);
        }
        self.detector.accept_waveform(frame.samples());
        let mut segment_finished = false;
        while !self.detector.is_empty() {
            segment_finished = true;
            self.detector.pop();
        }
        (self.detector.detected(), segment_finished)
    }

    /// Returns `true` if any speech is detected across `frames`, then resets the detector
    /// so no speech audio remains buffered inside native memory.
    pub fn has_speech_in_utterance(&mut self, frames: &[AudioFrame]) -> bool {
        self.reset();
        for frame in frames {
            if !frame.is_empty() {
                self.detector.accept_waveform(frame.samples());
            }
        }
        self.detector.flush();
        let has_speech = !self.detector.is_empty() || self.detector.detected();
        self.reset();
        has_speech
    }
}

impl VoiceActivityDetector for SherpaSileroVad {
    fn is_speech(&mut self, frame: &AudioFrame) -> Result<bool, VoicePipelineError> {
        if frame.is_empty() {
            return Ok(false);
        }
        self.detector.accept_waveform(frame.samples());
        let speech = !self.detector.is_empty() || self.detector.detected();
        while !self.detector.is_empty() {
            self.detector.pop();
        }
        Ok(speech)
    }
}

/// Temporary wake-word spotter backed by the verified `stt-zipformer-en-2023-06-26` model
/// until `kws-zipformer-gigaspeech-3.3m` clears redistribution.
///
/// Boosts the configured wake phrase via `compile_hotwords` and resets its rolling stream
/// as soon as the normalized transcript matches.
pub struct SttKeywordSpotter {
    recognizer: OnlineRecognizer,
    stream: sherpa_onnx::OnlineStream,
    hotwords: Option<String>,
    normalized_phrase: String,
}

impl SttKeywordSpotter {
    pub fn from_verified(
        has_controller: bool,
        cfg: &SttModelConfig,
        wake_phrase: &str,
    ) -> Result<Self, VoicePipelineError> {
        ensure_controller_role(has_controller)?;
        let phrase = if wake_phrase.trim().is_empty() {
            DEFAULT_WAKE_PHRASE
        } else {
            wake_phrase.trim()
        };
        let normalized_phrase = normalize_wake_text(phrase);
        let compiled = compile_hotwords(&[phrase], cfg.hotwords_score);
        let hotwords = (!compiled.trim().is_empty()).then_some(compiled);

        let mut config = OnlineRecognizerConfig::default();
        config.feat_config.sample_rate = SAMPLE_RATE_HZ as i32;
        config.feat_config.feature_dim = 80;
        config.model_config.transducer.encoder = Some(path_to_string(&cfg.encoder));
        config.model_config.transducer.decoder = Some(path_to_string(&cfg.decoder));
        config.model_config.transducer.joiner = Some(path_to_string(&cfg.joiner));
        config.model_config.tokens = Some(path_to_string(&cfg.tokens));
        config.model_config.modeling_unit = Some("bpe".to_owned());
        config.model_config.bpe_vocab = Some(path_to_string(&cfg.bpe_vocab));
        config.model_config.provider = Some(cfg.provider.sherpa_provider_name().to_owned());
        config.model_config.num_threads = cfg.num_threads as i32;
        config.model_config.debug = false;
        config.decoding_method = Some(cfg.decoding_method.to_owned());
        config.max_active_paths = cfg.max_active_paths as i32;
        config.enable_endpoint = true;
        config.hotwords_score = cfg.hotwords_score;
        if let Some(hw) = &hotwords {
            config.hotwords_buf = Some(hw.as_bytes().to_vec());
        }

        let recognizer =
            OnlineRecognizer::create(&config).ok_or_else(|| VoicePipelineError::Backend {
                stage: "kws_stt",
                message: "failed to create sherpa-onnx OnlineRecognizer for KWS".to_owned(),
            })?;
        let stream = match &hotwords {
            Some(hw) => recognizer.create_stream_with_hotwords(hw),
            None => recognizer.create_stream(),
        };
        Ok(Self {
            recognizer,
            stream,
            hotwords,
            normalized_phrase,
        })
    }

    pub fn reset(&mut self) {
        self.stream = match &self.hotwords {
            Some(hw) => self.recognizer.create_stream_with_hotwords(hw),
            None => self.recognizer.create_stream(),
        };
    }
}

impl KeywordSpotter for SttKeywordSpotter {
    fn detect(&mut self, frame: &AudioFrame) -> Result<bool, VoicePipelineError> {
        if frame.is_empty() || self.normalized_phrase.is_empty() {
            return Ok(false);
        }
        self.stream
            .accept_waveform(frame.sample_rate_hz() as i32, frame.samples());
        while self.recognizer.is_ready(&self.stream) {
            self.recognizer.decode(&self.stream);
        }
        let detected = self
            .recognizer
            .get_result(&self.stream)
            .map(|r| normalize_wake_text(&r.text).contains(&self.normalized_phrase))
            .unwrap_or(false);
        if detected {
            self.reset();
        }
        Ok(detected)
    }
}

fn normalize_wake_text(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn path_to_string(path: &std::path::Path) -> String {
    path.to_string_lossy().into_owned()
}
