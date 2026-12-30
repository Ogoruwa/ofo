//! Verified offline voice-pack configurations for `sherpa-onnx` on CPU/XNNPACK.

use std::path::{Path, PathBuf};

use crate::audio::{VoicePipelineError, ensure_controller_role};
use crate::manifest::{DEFAULT_MODELS, ModelSpec, verify_model_dir};

/// Pinned model identifier for streaming speech-to-text with `bpe.vocab` hotword boosting.
pub const STT_MODEL_ID: &str = "stt-zipformer-en-2023-06-26";

/// Pinned model identifier for keyword spotting (opt-in wake word).
pub const KWS_MODEL_ID: &str = "kws-zipformer-gigaspeech-3.3m";

/// Pinned model identifier for speaker verification embeddings.
pub const SV_MODEL_ID: &str = "sv-campplus-en-voxceleb";

/// Pinned model identifier for Silero voice activity detection.
pub const VAD_MODEL_ID: &str = "silero-vad";

/// Default number of CPU threads for `sherpa-onnx` inference.
pub const DEFAULT_NUM_THREADS: usize = 2;

/// Computes a conservative per-device thread count for offline STT/SV inference.
///
/// Uses `(logical_cores / 2).clamp(1, 4)` so mobile big.LITTLE SoCs and multi-core
/// desktops avoid ONNX Runtime thread-sync overhead beyond 4 threads.
pub fn recommended_num_threads() -> usize {
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(DEFAULT_NUM_THREADS);
    (cores / 2).clamp(1, 4)
}

/// Resolves an optional user override (`0` = auto) into a valid thread count (`1..=8`).
pub fn resolve_num_threads(override_threads: usize) -> usize {
    if override_threads == 0 {
        recommended_num_threads()
    } else {
        override_threads.clamp(1, 8)
    }
}

/// Default maximum active paths for modified beam search (supports top-3 hypotheses).
pub const DEFAULT_MAX_ACTIVE_PATHS: usize = 4;

/// Default hotword boost score for `modified_beam_search` with `bpe.vocab`.
pub const DEFAULT_HOTWORD_SCORE: f32 = 1.5;

/// Default cosine similarity threshold for speaker verification matches.
pub const DEFAULT_SPEAKER_MATCH_THRESHOLD: f32 = 0.55;

/// Execution provider for offline voice inference.
///
/// Android NNAPI is intentionally excluded because it is deprecated and inconsistent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExecutionProvider {
    /// Default portable CPU / XNNPACK backend.
    #[default]
    CpuXnnpack,
    /// Optional LiteRT delegate when available on the device.
    LiteRt,
    /// Optional vendor NPU delegate when available on the device.
    VendorNpu,
}

impl ExecutionProvider {
    pub const fn sherpa_provider_name(self) -> &'static str {
        match self {
            Self::CpuXnnpack => "cpu",
            Self::LiteRt => "litert",
            Self::VendorNpu => "npu",
        }
    }
}

/// Feature flags controlling which optional voice models are verified and loaded.
///
/// Push-to-talk without speaker enrollment only needs STT (`enable_kws: false`,
/// `enable_speaker_verification: false`, `enable_vad: false`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VoicePackFeatures {
    pub enable_kws: bool,
    pub enable_speaker_verification: bool,
    pub enable_vad: bool,
}

/// Verified runtime configuration for `stt-zipformer-en-2023-06-26`.
#[derive(Debug, Clone, PartialEq)]
pub struct SttModelConfig {
    pub encoder: PathBuf,
    pub decoder: PathBuf,
    pub joiner: PathBuf,
    pub tokens: PathBuf,
    pub bpe_model: PathBuf,
    pub bpe_vocab: PathBuf,
    pub decoding_method: &'static str,
    pub max_active_paths: usize,
    pub hotwords_score: f32,
    pub provider: ExecutionProvider,
    pub num_threads: usize,
}

/// Verified runtime configuration for `kws-zipformer-gigaspeech-3.3m`.
#[derive(Debug, Clone, PartialEq)]
pub struct KwsModelConfig {
    pub encoder: PathBuf,
    pub decoder: PathBuf,
    pub joiner: PathBuf,
    pub tokens: PathBuf,
    pub bpe_model: PathBuf,
    pub provider: ExecutionProvider,
    pub num_threads: usize,
    pub keywords_score: f32,
    pub keywords_threshold: f32,
}

/// Verified runtime configuration for `sv-campplus-en-voxceleb`.
#[derive(Debug, Clone, PartialEq)]
pub struct SpeakerModelConfig {
    pub model: PathBuf,
    pub provider: ExecutionProvider,
    pub num_threads: usize,
    pub match_threshold: f32,
}

/// Verified runtime configuration for `silero-vad`.
#[derive(Debug, Clone, PartialEq)]
pub struct VadModelConfig {
    pub model: PathBuf,
    pub provider: ExecutionProvider,
    pub num_threads: usize,
    pub threshold: f32,
    pub min_silence_duration: f32,
    pub min_speech_duration: f32,
    pub window_size: i32,
    pub max_speech_duration: f32,
}

/// Bundle of BLAKE3-verified offline model configurations.
///
/// Only STT is always required; KWS, speaker verification, and Silero VAD models are
/// verified and loaded only when enabled via [`VoicePackFeatures`].
#[derive(Debug, Clone, PartialEq)]
pub struct VerifiedVoicePack {
    pub stt: SttModelConfig,
    pub kws: Option<KwsModelConfig>,
    pub speaker: Option<SpeakerModelConfig>,
    pub vad: Option<VadModelConfig>,
}

fn find_default_model(id: &str) -> &'static ModelSpec {
    DEFAULT_MODELS
        .iter()
        .find(|m| m.id == id)
        .expect("pinned default voice model must exist in DEFAULT_MODELS")
}

fn file_in_verified(paths: &[PathBuf], expected_name: &str) -> PathBuf {
    paths
        .iter()
        .find(|p| p.file_name().and_then(|n| n.to_str()) == Some(expected_name))
        .cloned()
        .expect("verified model path list must contain all pinned files")
}

/// Verifies any additional runtime model directory (such as a denoiser or Silero VAD model)
/// through the same fail-closed BLAKE3 and unexpected-file gate before loading.
pub fn verify_additional_model(
    spec: &ModelSpec,
    model_dir: &Path,
) -> Result<Vec<PathBuf>, VoicePipelineError> {
    Ok(verify_model_dir(spec, model_dir)?)
}

impl VerifiedVoicePack {
    /// Verifies the required STT model—and optionally KWS and speaker verification models
    /// when enabled in `features`—against the pinned BLAKE3 digests in [`DEFAULT_MODELS`]
    /// before constructing any `sherpa-onnx` config paths.
    ///
    /// Target-only Nodes (`has_controller == false`) fail closed before touching the filesystem.
    pub fn load(
        models_root: &Path,
        has_controller: bool,
        provider: ExecutionProvider,
        features: VoicePackFeatures,
    ) -> Result<Self, VoicePipelineError> {
        Self::load_with_threads(models_root, has_controller, provider, features, 0)
    }

    /// Same as [`Self::load`], with an optional `num_threads_override` (`0` = auto per device).
    ///
    /// Background KWS and Silero VAD stay pinned to `1` thread for lower idle power draw.
    pub fn load_with_threads(
        models_root: &Path,
        has_controller: bool,
        provider: ExecutionProvider,
        features: VoicePackFeatures,
        num_threads_override: usize,
    ) -> Result<Self, VoicePipelineError> {
        ensure_controller_role(has_controller)?;
        let num_threads = resolve_num_threads(num_threads_override);

        let stt_spec = find_default_model(STT_MODEL_ID);
        let stt_paths = verify_model_dir(stt_spec, &models_root.join(STT_MODEL_ID))?;

        let kws = if features.enable_kws {
            let kws_spec = find_default_model(KWS_MODEL_ID);
            let kws_paths = verify_model_dir(kws_spec, &models_root.join(KWS_MODEL_ID))?;
            Some(KwsModelConfig {
                encoder: file_in_verified(
                    &kws_paths,
                    "encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx",
                ),
                decoder: file_in_verified(
                    &kws_paths,
                    "decoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx",
                ),
                joiner: file_in_verified(
                    &kws_paths,
                    "joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx",
                ),
                tokens: file_in_verified(&kws_paths, "tokens.txt"),
                bpe_model: file_in_verified(&kws_paths, "bpe.model"),
                provider,
                num_threads: 1,
                keywords_score: 1.5,
                keywords_threshold: 0.25,
            })
        } else {
            None
        };

        let speaker = if features.enable_speaker_verification {
            let sv_spec = find_default_model(SV_MODEL_ID);
            let sv_paths = verify_model_dir(sv_spec, &models_root.join(SV_MODEL_ID))?;
            Some(SpeakerModelConfig {
                model: file_in_verified(
                    &sv_paths,
                    "3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx",
                ),
                provider,
                num_threads,
                match_threshold: DEFAULT_SPEAKER_MATCH_THRESHOLD,
            })
        } else {
            None
        };

        let vad = if features.enable_vad {
            let vad_spec = find_default_model(VAD_MODEL_ID);
            let vad_paths = verify_model_dir(vad_spec, &models_root.join(VAD_MODEL_ID))?;
            Some(VadModelConfig {
                model: file_in_verified(&vad_paths, "silero_vad.onnx"),
                provider,
                num_threads: 1,
                threshold: 0.5,
                min_silence_duration: 0.25,
                min_speech_duration: 0.1,
                window_size: 512,
                max_speech_duration: 30.0,
            })
        } else {
            None
        };

        Ok(Self {
            stt: SttModelConfig {
                encoder: file_in_verified(
                    &stt_paths,
                    "encoder-epoch-99-avg-1-chunk-16-left-128.int8.onnx",
                ),
                decoder: file_in_verified(
                    &stt_paths,
                    "decoder-epoch-99-avg-1-chunk-16-left-128.int8.onnx",
                ),
                joiner: file_in_verified(
                    &stt_paths,
                    "joiner-epoch-99-avg-1-chunk-16-left-128.int8.onnx",
                ),
                tokens: file_in_verified(&stt_paths, "tokens.txt"),
                bpe_model: file_in_verified(&stt_paths, "bpe.model"),
                bpe_vocab: file_in_verified(&stt_paths, "bpe.vocab"),
                decoding_method: "modified_beam_search",
                max_active_paths: DEFAULT_MAX_ACTIVE_PATHS,
                hotwords_score: DEFAULT_HOTWORD_SCORE,
                provider,
                num_threads,
            },
            kws,
            speaker,
            vad,
        })
    }
}

/// Compiles catalog phrases, active Peer names, and aliases into deterministic
/// `sherpa-onnx` hotword lines for `modified_beam_search` + `bpe.vocab`.
///
/// Filters out opaque machine identifiers (e.g. base32/hex node IDs containing digits
/// or long single tokens without spaces) because a single `<unk>` entry causes
/// `sherpa-onnx` to reject hotwords during recognizer initialization.
pub fn compile_hotwords(phrases: &[&str], boost: f32) -> String {
    let mut lines = Vec::new();
    for raw in phrases {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let cleaned_words: Vec<String> = trimmed
            .chars()
            .map(|c| if c.is_ascii_punctuation() { ' ' } else { c })
            .collect::<String>()
            .split_whitespace()
            .filter(|w| !w.is_empty())
            .map(str::to_owned)
            .collect();
        if cleaned_words.is_empty() {
            continue;
        }
        if !cleaned_words.iter().all(|w| is_encodable_hotword_token(w)) {
            continue;
        }
        let upper = cleaned_words.join(" ").to_uppercase();
        lines.push(format!("{upper} :{boost:.2}"));
    }
    lines.sort();
    lines.dedup();
    lines.join("\n")
}

fn is_encodable_hotword_token(token: &str) -> bool {
    // Reject long opaque tokens (base32/hex node IDs, hashes) and tokens with digits/symbols
    // that are absent from `bpe.vocab`. ASCII punctuation is replaced with spaces above.
    if token.len() > 24 {
        return false;
    }
    token.chars().all(|c| c.is_ascii_alphabetic())
}

#[cfg(test)]
mod hotword_tests {
    use super::compile_hotwords;

    #[test]
    fn compile_hotwords_skips_base32_node_ids_and_digits() {
        let out = compile_hotwords(
            &[
                "mute audio",
                "XEMP6ZWGTR7O2QP3U35IMZFIPQDWZDKNRFPCGVNORVA4HQ3Z5M2Q",
                "office-laptop",
                "paired-device",
                "node 2",
                "Ofo, listen",
            ],
            1.5,
        );
        assert_eq!(
            out,
            "MUTE AUDIO :1.50\nOFFICE LAPTOP :1.50\nOFO LISTEN :1.50\nPAIRED DEVICE :1.50"
        );
    }
}
