//! Timing-only voice telemetry and Control API lifecycle events.
//!
//! These structs intentionally carry zero audio samples, zero transcripts, zero OTP codes,
//! and zero passwords so they are safe to emit over local IPC and diagnostic metrics.

use ofo_catalog::Tier;

/// Stage-level latency timings for a single voice interaction (milliseconds).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VoiceTimingTelemetry {
    pub vad_ms: u64,
    pub stt_ms: u64,
    pub noise_rtt_ms: Option<u64>,
    pub exec_ms: Option<u64>,
}

impl VoiceTimingTelemetry {
    /// Returns the sum of all recorded stage durations.
    pub const fn total_ms(self) -> u64 {
        let mut total = self.vad_ms.saturating_add(self.stt_ms);
        if let Some(rtt) = self.noise_rtt_ms {
            total = total.saturating_add(rtt);
        }
        if let Some(exec) = self.exec_ms {
            total = total.saturating_add(exec);
        }
        total
    }
}

/// Control API lifecycle events emitted during voice capture and execution.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VoiceLifecycleEvent {
    WakeDetected,
    ListeningStarted,
    ListeningEnded {
        timing: VoiceTimingTelemetry,
    },
    Parsed {
        hypothesis_count: usize,
        /// Top hypothesis confidence when provided by the STT backend (`None` if unknown).
        top_confidence: Option<f32>,
    },
    Dispatched {
        target_tier: Tier,
    },
    Completed {
        timing: VoiceTimingTelemetry,
        succeeded: bool,
    },
}
