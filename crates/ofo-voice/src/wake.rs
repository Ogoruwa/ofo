//! Opt-in wake-word configuration, phonetic collision linting, and 3-speak calibration.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ofo_controller::{
    LintWarningKind, PeerDirectory, TriggerKind, TriggerLintReport, lint_trigger_phrase,
};

use crate::audio::{AudioFrame, VoicePipelineError};
use crate::pipeline::KeywordSpotter;

/// Default opt-in wake phrase for `kws-zipformer-gigaspeech-3.3m`.
pub const DEFAULT_WAKE_PHRASE: &str = "Ofo, listen";

/// Number of spoken enrollment takes required to activate a custom wake phrase.
pub const REQUIRED_CALIBRATION_TAKES: usize = 3;

/// Persistent platform disclosures surfaced whenever wake-word listening is enabled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WakeWordWarning {
    pub battery_impact: &'static str,
    pub android_mic_indicator: &'static str,
}

impl Default for WakeWordWarning {
    fn default() -> Self {
        Self {
            battery_impact: "Always-on wake-word listening increases battery usage compared to push-to-talk.",
            android_mic_indicator: "Android displays a persistent microphone indicator while wake-word listening is active.",
        }
    }
}

/// Validated wake-word configuration ready for keyword compilation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WakePhraseConfig {
    pub phrase: String,
    pub is_custom: bool,
    pub warning: WakeWordWarning,
}

impl Default for WakePhraseConfig {
    fn default() -> Self {
        Self {
            phrase: DEFAULT_WAKE_PHRASE.to_owned(),
            is_custom: false,
            warning: WakeWordWarning::default(),
        }
    }
}

/// Validates a candidate custom wake phrase using `ofo-controller`'s trigger linter.
///
/// Requires 2–4 words, at least 3 syllables, no shadowed safety keywords, and checks
/// phonetic collisions against `ofo-catalog`, paired Peer names, and existing triggers.
pub fn validate_wake_phrase(
    phrase: &str,
    directory: &PeerDirectory,
    existing_triggers: &[&str],
) -> Result<TriggerLintReport, VoicePipelineError> {
    let report = lint_trigger_phrase(
        phrase,
        TriggerKind::WakePhrase,
        directory,
        existing_triggers,
    );

    if report.has_blocking_errors() {
        let message = report
            .warnings
            .iter()
            .map(|w| w.message.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        return Err(VoicePipelineError::InvalidWakePhrase(message));
    }

    let has_weak_shape = report.warnings.iter().any(|w| {
        matches!(
            w.kind,
            LintWarningKind::WeakWakePhrase | LintWarningKind::SingleSyllable
        )
    });
    if has_weak_shape {
        return Err(VoicePipelineError::InvalidWakePhrase(
            "Custom wake phrase must be 2 to 4 words and at least 3 syllables.".to_owned(),
        ));
    }

    Ok(report)
}

/// Collects 3 spoken enrollment takes for a validated custom wake phrase.
///
/// Each submitted [`AudioFrame`] is wiped immediately after scoring so no audio is retained.
#[derive(Debug)]
pub struct WakePhraseCalibrator {
    phrase: String,
    accepted_takes: usize,
    confidence_sum: f32,
    min_confidence: f32,
}

/// Result produced once all 3 spoken calibration takes pass.
#[derive(Debug, Clone, PartialEq)]
pub struct CalibratedWakePhrase {
    pub config: WakePhraseConfig,
    pub average_confidence: f32,
}

impl WakePhraseCalibrator {
    pub fn new(
        phrase: &str,
        directory: &PeerDirectory,
        existing_triggers: &[&str],
        min_confidence: f32,
    ) -> Result<Self, VoicePipelineError> {
        let report = validate_wake_phrase(phrase, directory, existing_triggers)?;
        Ok(Self {
            phrase: report.normalized_phrase,
            accepted_takes: 0,
            confidence_sum: 0.0,
            min_confidence,
        })
    }

    pub fn accepted_takes(&self) -> usize {
        self.accepted_takes
    }

    pub fn remaining_takes(&self) -> usize {
        REQUIRED_CALIBRATION_TAKES.saturating_sub(self.accepted_takes)
    }

    /// Evaluates one spoken calibration take, wipes the frame immediately, and returns
    /// `Some(CalibratedWakePhrase)` when the 3rd take succeeds.
    pub fn record_take(
        &mut self,
        frame: &mut AudioFrame,
        vad_detected_speech: bool,
        keyword_confidence: f32,
    ) -> Result<Option<CalibratedWakePhrase>, VoicePipelineError> {
        let is_empty = frame.is_empty();
        // Always wipe incoming calibration audio before any branching or return.
        frame.wipe();

        let next_take = self.accepted_takes + 1;
        if is_empty || !vad_detected_speech {
            return Err(VoicePipelineError::CalibrationRejected {
                take: next_take,
                reason: "no speech detected".to_owned(),
            });
        }
        if !keyword_confidence.is_finite() || keyword_confidence < self.min_confidence {
            return Err(VoicePipelineError::CalibrationRejected {
                take: next_take,
                reason: "phrase did not meet confidence threshold".to_owned(),
            });
        }

        self.accepted_takes = next_take;
        self.confidence_sum += keyword_confidence;

        if self.accepted_takes == REQUIRED_CALIBRATION_TAKES {
            let avg = self.confidence_sum / REQUIRED_CALIBRATION_TAKES as f32;
            Ok(Some(CalibratedWakePhrase {
                config: WakePhraseConfig {
                    phrase: self.phrase.clone(),
                    is_custom: true,
                    warning: WakeWordWarning::default(),
                },
                average_confidence: avg,
            }))
        } else {
            Ok(None)
        }
    }
}

/// Cross-platform gate and cooldown controller for a continuous wake-word (KWS) loop.
///
/// Enforces three invariants regardless of backend (`SttKeywordSpotter` today or a
/// dedicated KWS model later):
/// - Never runs inference while disabled or paused.
/// - Always wipes incoming [`AudioFrame`] samples before returning (zero retention).
/// - Applies a frame cooldown after a match so a single utterance triggers once.
#[derive(Debug, Clone)]
pub struct KwsMonitor {
    enabled: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    cooldown_frames: usize,
    cooldown_remaining: usize,
}

impl KwsMonitor {
    pub fn new(enabled: Arc<AtomicBool>, paused: Arc<AtomicBool>, cooldown_frames: usize) -> Self {
        Self {
            enabled,
            paused,
            cooldown_frames,
            cooldown_remaining: 0,
        }
    }

    pub fn is_active(&self) -> bool {
        self.enabled.load(Ordering::SeqCst) && !self.paused.load(Ordering::SeqCst)
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::SeqCst);
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::SeqCst);
    }

    pub fn reset_cooldown(&mut self) {
        self.cooldown_remaining = 0;
    }

    /// Evaluates one frame through `spotter`, wipes the frame unconditionally, and returns
    /// `Ok(true)` when the wake phrase fires outside cooldown.
    pub fn process_frame(
        &mut self,
        spotter: &mut impl KeywordSpotter,
        frame: &mut AudioFrame,
    ) -> Result<bool, VoicePipelineError> {
        if !self.is_active() {
            frame.wipe();
            self.cooldown_remaining = 0;
            return Ok(false);
        }

        if self.cooldown_remaining > 0 {
            self.cooldown_remaining -= 1;
            frame.wipe();
            return Ok(false);
        }

        let res = spotter.detect(frame);
        frame.wipe();
        let triggered = res?;
        if triggered {
            self.cooldown_remaining = self.cooldown_frames;
        }
        Ok(triggered)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockSpotter {
        trigger: bool,
        calls: usize,
    }

    impl KeywordSpotter for MockSpotter {
        fn detect(&mut self, _frame: &AudioFrame) -> Result<bool, VoicePipelineError> {
            self.calls += 1;
            Ok(self.trigger)
        }
    }

    #[test]
    fn kws_monitor_skips_when_disabled_or_paused_and_wipes_frame() {
        let enabled = Arc::new(AtomicBool::new(false));
        let paused = Arc::new(AtomicBool::new(false));
        let mut monitor = KwsMonitor::new(enabled.clone(), paused.clone(), 2);
        let mut spotter = MockSpotter {
            trigger: true,
            calls: 0,
        };

        let mut frame = AudioFrame::from_f32(vec![0.5; 160], 16_000, 1).unwrap();
        assert!(!monitor.process_frame(&mut spotter, &mut frame).unwrap());
        assert_eq!(spotter.calls, 0);
        assert!(frame.samples().iter().all(|s| *s == 0.0));

        enabled.store(true, Ordering::SeqCst);
        paused.store(true, Ordering::SeqCst);
        let mut frame2 = AudioFrame::from_f32(vec![0.5; 160], 16_000, 1).unwrap();
        assert!(!monitor.process_frame(&mut spotter, &mut frame2).unwrap());
        assert_eq!(spotter.calls, 0);
        assert!(frame2.samples().iter().all(|s| *s == 0.0));
    }

    #[test]
    fn kws_monitor_triggers_once_then_respects_cooldown() {
        let enabled = Arc::new(AtomicBool::new(true));
        let paused = Arc::new(AtomicBool::new(false));
        let mut monitor = KwsMonitor::new(enabled, paused, 2);
        let mut spotter = MockSpotter {
            trigger: true,
            calls: 0,
        };

        let mut f1 = AudioFrame::from_f32(vec![0.2; 160], 16_000, 1).unwrap();
        let mut f2 = AudioFrame::from_f32(vec![0.2; 160], 16_000, 1).unwrap();
        let mut f3 = AudioFrame::from_f32(vec![0.2; 160], 16_000, 1).unwrap();
        let mut f4 = AudioFrame::from_f32(vec![0.2; 160], 16_000, 1).unwrap();

        assert!(monitor.process_frame(&mut spotter, &mut f1).unwrap());
        assert!(!monitor.process_frame(&mut spotter, &mut f2).unwrap());
        assert!(!monitor.process_frame(&mut spotter, &mut f3).unwrap());
        assert!(monitor.process_frame(&mut spotter, &mut f4).unwrap());
        assert_eq!(spotter.calls, 2);
        assert!(f1.samples().iter().all(|s| *s == 0.0));
        assert!(f4.samples().iter().all(|s| *s == 0.0));
    }
}
