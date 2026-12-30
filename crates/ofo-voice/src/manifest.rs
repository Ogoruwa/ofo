//! Voice-pack manifest definitions and fail-closed BLAKE3 / redistribution gates.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use thiserror::Error;

const HASH_BUF_LEN: usize = 64 * 1024;

/// Redistribution clearance state for a voice model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RedistributionStatus {
    Cleared,
    Uncleared,
}

impl RedistributionStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cleared => "cleared",
            Self::Uncleared => "uncleared",
        }
    }
}

/// One expected runtime file inside a model directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelFileSpec {
    pub path: &'static str,
    pub blake3: &'static str,
}

/// Metadata and pinned file digests for one offline voice model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelSpec {
    pub id: &'static str,
    pub role: &'static str,
    pub source_url: &'static str,
    pub archive_blake3: Option<&'static str>,
    pub stated_license: &'static str,
    pub training_data: &'static str,
    pub redistribution_status: RedistributionStatus,
    pub bundled: bool,
    pub files: &'static [ModelFileSpec],
}

/// Fail-closed verification errors for voice-pack loading and release packaging.
#[derive(Debug, Error)]
pub enum VoicePackError {
    #[error("I/O error verifying voice model `{model_id}` at {path}: {source}")]
    Io {
        model_id: &'static str,
        path: String,
        #[source]
        source: io::Error,
    },

    #[error("missing expected file `{file}` for voice model `{model_id}`")]
    MissingFile {
        model_id: &'static str,
        file: &'static str,
    },

    #[error("unexpected entry `{entry}` in model directory for `{model_id}`")]
    UnexpectedFile {
        model_id: &'static str,
        entry: String,
    },

    #[error("BLAKE3 mismatch for `{model_id}/{file}`: expected {expected}, got {actual}")]
    HashMismatch {
        model_id: &'static str,
        file: &'static str,
        expected: &'static str,
        actual: String,
    },

    #[error(
        "voice model `{model_id}` has redistribution_status `{status}`; refusing release packaging until cleared"
    )]
    UnclearedRedistribution {
        model_id: &'static str,
        status: &'static str,
    },
}

pub use crate::generated::models_manifest::DEFAULT_MODELS;

/// Computes the streaming lowercase hex BLAKE3 digest of a file without loading it all into RAM.
pub fn blake3_file_hex(path: &Path) -> Result<String, io::Error> {
    let mut file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; HASH_BUF_LEN];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().to_hex().to_string())
}

/// Fail-closed runtime verification gate called **before** `sherpa-onnx` opens any model path.
///
/// Rejects:
/// - Any unexpected file or subdirectory present in `model_dir`.
/// - Any missing expected file.
/// - Any symlink or non-regular file.
/// - Any BLAKE3 hash mismatch against `model.files`.
pub fn verify_model_dir(
    model: &ModelSpec,
    model_dir: &Path,
) -> Result<Vec<PathBuf>, VoicePackError> {
    let expected_names: BTreeSet<&str> = model.files.iter().map(|f| f.path).collect();

    let entries = fs::read_dir(model_dir).map_err(|source| VoicePackError::Io {
        model_id: model.id,
        path: model_dir.display().to_string(),
        source,
    })?;

    for entry_res in entries {
        let entry = entry_res.map_err(|source| VoicePackError::Io {
            model_id: model.id,
            path: model_dir.display().to_string(),
            source,
        })?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !expected_names.contains(name.as_str()) {
            return Err(VoicePackError::UnexpectedFile {
                model_id: model.id,
                entry: name,
            });
        }
    }

    let mut verified_paths = Vec::with_capacity(model.files.len());
    for file_spec in model.files {
        let full_path = model_dir.join(file_spec.path);
        let meta = match fs::symlink_metadata(&full_path) {
            Ok(m) => m,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                return Err(VoicePackError::MissingFile {
                    model_id: model.id,
                    file: file_spec.path,
                });
            }
            Err(source) => {
                return Err(VoicePackError::Io {
                    model_id: model.id,
                    path: full_path.display().to_string(),
                    source,
                });
            }
        };
        if !meta.file_type().is_file() {
            return Err(VoicePackError::UnexpectedFile {
                model_id: model.id,
                entry: file_spec.path.to_owned(),
            });
        }

        let actual = blake3_file_hex(&full_path).map_err(|source| VoicePackError::Io {
            model_id: model.id,
            path: full_path.display().to_string(),
            source,
        })?;
        if actual != file_spec.blake3 {
            return Err(VoicePackError::HashMismatch {
                model_id: model.id,
                file: file_spec.path,
                expected: file_spec.blake3,
                actual,
            });
        }
        verified_paths.push(full_path);
    }

    Ok(verified_paths)
}

/// Fail-closed release packaging gate refusing any **bundled** model whose
/// `redistribution_status != "cleared"`.
pub fn check_release_redistribution(models: &[ModelSpec]) -> Result<(), VoicePackError> {
    for model in models {
        if model.bundled && model.redistribution_status != RedistributionStatus::Cleared {
            return Err(VoicePackError::UnclearedRedistribution {
                model_id: model.id,
                status: model.redistribution_status.as_str(),
            });
        }
    }
    Ok(())
}
