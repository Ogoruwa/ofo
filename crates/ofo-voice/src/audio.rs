//! RAM-only 16 kHz mono audio buffers and strict controller/dual role gating.

use std::fmt;

use thiserror::Error;
use zeroize::{Zeroize, Zeroizing};

use crate::manifest::VoicePackError;

/// Required audio sample rate for all `ofo-voice` models (16 kHz).
pub const SAMPLE_RATE_HZ: u32 = 16_000;

/// Required channel count for all `ofo-voice` models (mono).
pub const MONO_CHANNELS: u8 = 1;

/// Errors returned by the `ofo-voice` RAM-only audio pipeline.
#[derive(Debug, Error)]
pub enum VoicePipelineError {
    #[error(
        "voice pipeline requires controller or dual node role; target-only nodes never load audio capture or ofo-voice"
    )]
    ControllerRoleRequired,

    #[error(
        "unsupported audio format: expected 16 kHz mono, got {sample_rate_hz} Hz / {channels} ch"
    )]
    UnsupportedAudioFormat { sample_rate_hz: u32, channels: u8 },

    #[error("voice pack verification failed: {0}")]
    VoicePack(#[from] VoicePackError),

    #[error("wake phrase validation failed: {0}")]
    InvalidWakePhrase(String),

    #[error("wake phrase calibration rejected take {take}: {reason}")]
    CalibrationRejected { take: usize, reason: String },

    #[error("audio backend error ({stage}): {message}")]
    Backend {
        stage: &'static str,
        message: String,
    },
}

/// Fail-closed role gate ensuring target-only Nodes never initialize `ofo-voice` or audio capture.
pub fn ensure_controller_role(has_controller: bool) -> Result<(), VoicePipelineError> {
    if !has_controller {
        return Err(VoicePipelineError::ControllerRoleRequired);
    }
    Ok(())
}

/// Volatile RAM-only 16 kHz mono PCM frame backed by `Zeroizing<Vec<f32>>`.
///
/// Audio samples in Ofo-owned Rust buffers are automatically wiped on [`Drop`] and can be
/// wiped early via [`AudioFrame::wipe`]. When passing audio into native C/C++ libraries
/// (such as `sherpa-onnx`), internal copies held inside the native library are outside
/// Rust's `Zeroizing` scope. Its `Debug` implementation never prints sample data.
pub struct AudioFrame {
    samples: Zeroizing<Vec<f32>>,
    sample_rate_hz: u32,
    channels: u8,
}

impl fmt::Debug for AudioFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AudioFrame")
            .field("sample_count", &self.samples.len())
            .field("sample_rate_hz", &self.sample_rate_hz)
            .field("channels", &self.channels)
            .finish()
    }
}

impl AudioFrame {
    /// Creates a new validated 16 kHz mono frame stored in `Zeroizing` RAM.
    pub fn from_f32(
        samples: Vec<f32>,
        sample_rate_hz: u32,
        channels: u8,
    ) -> Result<Self, VoicePipelineError> {
        if sample_rate_hz != SAMPLE_RATE_HZ || channels != MONO_CHANNELS {
            let mut doomed = Zeroizing::new(samples);
            doomed.zeroize();
            return Err(VoicePipelineError::UnsupportedAudioFormat {
                sample_rate_hz,
                channels,
            });
        }
        Ok(Self {
            samples: Zeroizing::new(samples),
            sample_rate_hz,
            channels,
        })
    }

    /// Converts 16-bit signed PCM into normalized `[-1.0, 1.0]` `f32` inside `Zeroizing` RAM
    /// and wipes the input buffer immediately after conversion.
    pub fn from_pcm_i16(
        pcm: &mut [i16],
        sample_rate_hz: u32,
        channels: u8,
    ) -> Result<Self, VoicePipelineError> {
        if sample_rate_hz != SAMPLE_RATE_HZ || channels != MONO_CHANNELS {
            pcm.zeroize();
            return Err(VoicePipelineError::UnsupportedAudioFormat {
                sample_rate_hz,
                channels,
            });
        }
        let mut out = Zeroizing::new(Vec::with_capacity(pcm.len()));
        for sample in pcm.iter() {
            out.push(f32::from(*sample) / 32_768.0);
        }
        pcm.zeroize();
        Ok(Self {
            samples: out,
            sample_rate_hz,
            channels,
        })
    }

    pub const fn sample_rate_hz(&self) -> u32 {
        self.sample_rate_hz
    }

    pub const fn channels(&self) -> u8 {
        self.channels
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    pub fn samples(&self) -> &[f32] {
        &self.samples
    }

    pub fn samples_mut(&mut self) -> &mut [f32] {
        &mut self.samples
    }

    /// Immediately zeroes all PCM samples in RAM and clears the buffer length.
    pub fn wipe(&mut self) {
        self.samples.zeroize();
        self.samples.clear();
    }
}

/// Wipes a slice of audio frames immediately in place.
pub fn wipe_frames(frames: &mut [AudioFrame]) {
    for frame in frames {
        frame.wipe();
    }
}
