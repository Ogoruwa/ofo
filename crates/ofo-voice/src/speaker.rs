//! Speaker verification embeddings and fail-closed authorization rules.

use std::fmt;

use ofo_catalog::Tier;
use zeroize::Zeroizing;

/// Voice embedding vector held in `Zeroizing` RAM with redacted `Debug` output.
pub struct SpeakerEmbedding(Zeroizing<Vec<f32>>);

impl fmt::Debug for SpeakerEmbedding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SpeakerEmbedding")
            .field("dims", &self.0.len())
            .finish()
    }
}

impl SpeakerEmbedding {
    pub fn new(values: Vec<f32>) -> Self {
        Self(Zeroizing::new(values))
    }

    pub fn dims(&self) -> usize {
        self.0.len()
    }

    pub fn as_slice(&self) -> &[f32] {
        &self.0
    }

    /// Computes cosine similarity in `[-1.0, 1.0]`; returns `0.0` if dimensions mismatch
    /// or either vector has zero norm.
    pub fn cosine_similarity(&self, other: &Self) -> f32 {
        if self.0.len() != other.0.len() || self.0.is_empty() {
            return 0.0;
        }
        let mut dot = 0.0f32;
        let mut norm_a = 0.0f32;
        let mut norm_b = 0.0f32;
        for (&a, &b) in self.0.iter().zip(other.0.iter()) {
            dot += a * b;
            norm_a += a * a;
            norm_b += b * b;
        }
        let denom = norm_a.sqrt() * norm_b.sqrt();
        if denom == 0.0 || !denom.is_finite() {
            return 0.0;
        }
        (dot / denom).clamp(-1.0, 1.0)
    }
}

/// Result of comparing an utterance embedding against the enrolled owner voiceprint.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SpeakerMatchOutcome {
    Matched { similarity: f32 },
    Mismatch { similarity: f32 },
    NotEnrolled,
}

impl SpeakerMatchOutcome {
    pub fn from_similarity(similarity: f32, threshold: f32) -> Self {
        if similarity.is_finite() && similarity >= threshold {
            Self::Matched { similarity }
        } else {
            Self::Mismatch { similarity }
        }
    }
}

/// How the current voice utterance was triggered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TriggerSource {
    #[default]
    PushToTalk,
    WakeWord,
}

/// Channel used to confirm a Tier 2 action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmationChannel {
    /// Hands-free voice confirmation (no physical press).
    Voice,
    /// Voice confirmation following an explicit physical push-to-talk press.
    VoiceAfterPushToTalk,
    /// Tap or typed confirmation in the Controller UI/CLI.
    TapOrText,
}

/// Authorization outcome enforced by the Controller's speaker-verification gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpeakerGateDecision {
    Allow,
    RequireTapOrTextOrPtt { reason: &'static str },
    Refuse { reason: &'static str },
    RequireFreshUnlock { tier: Tier },
    RequireFreshUnlockAndOtp { tier: Tier },
}

/// Local Tier 9 Halt requires neither fresh unlock nor OTP.
pub const fn evaluate_local_halt() -> SpeakerGateDecision {
    SpeakerGateDecision::Allow
}

/// Evaluates the fail-closed speaker-verification policy for remote commands:
///
/// 1. In-session `cancel` is **always** accepted regardless of speaker match.
/// 2. Remote Tier 9 `Kill` requires permission and a fresh local Controller unlock (**no OTP**).
///    For local Halt, use [`evaluate_local_halt`], which requires neither.
/// 3. Tiers 3 and 4 require fresh local Controller unlock and authenticator OTP on the Target.
/// 4. Enrolled voice + non-match fails closed at Tiers 0–1 and refuses Tier 2 voice confirmation.
/// 5. No enrolled voice or wake-word initiation requires tap, typed text, or a physical
///    push-to-talk press for Tier 2 (never hands-free voice-only).
pub fn evaluate_speaker_gate(
    tier: Tier,
    is_cancel_in_session: bool,
    speaker_match: SpeakerMatchOutcome,
    trigger_source: TriggerSource,
    confirmation_channel: Option<ConfirmationChannel>,
) -> SpeakerGateDecision {
    if is_cancel_in_session {
        return SpeakerGateDecision::Allow;
    }

    if tier == Tier::Kill {
        return SpeakerGateDecision::RequireFreshUnlock { tier };
    }

    if matches!(tier, Tier::Destructive | Tier::Privileged) {
        return SpeakerGateDecision::RequireFreshUnlockAndOtp { tier };
    }

    if matches!(speaker_match, SpeakerMatchOutcome::Mismatch { .. }) {
        return match (tier, confirmation_channel) {
            (Tier::Read | Tier::Reversible, _) => SpeakerGateDecision::Refuse {
                reason: "Speaker did not match the enrolled voice profile.",
            },
            (
                Tier::Disruptive,
                Some(ConfirmationChannel::Voice | ConfirmationChannel::VoiceAfterPushToTalk),
            ) => SpeakerGateDecision::Refuse {
                reason: "Voice confirmation refused because speaker did not match the enrolled voice profile.",
            },
            (Tier::Disruptive, None) => SpeakerGateDecision::RequireTapOrTextOrPtt {
                reason: "Confirm with a tap or typed text.",
            },
            (Tier::Disruptive, Some(ConfirmationChannel::TapOrText)) => SpeakerGateDecision::Allow,
            _ => SpeakerGateDecision::Refuse {
                reason: "Speaker did not match the enrolled voice profile.",
            },
        };
    }

    if tier == Tier::Disruptive {
        let hands_free_disallowed = matches!(speaker_match, SpeakerMatchOutcome::NotEnrolled)
            || trigger_source == TriggerSource::WakeWord;
        if hands_free_disallowed {
            return match confirmation_channel {
                Some(
                    ConfirmationChannel::TapOrText | ConfirmationChannel::VoiceAfterPushToTalk,
                ) => SpeakerGateDecision::Allow,
                Some(ConfirmationChannel::Voice) | None => {
                    SpeakerGateDecision::RequireTapOrTextOrPtt {
                        reason: if trigger_source == TriggerSource::WakeWord {
                            "Wake-word commands require a tap, typed confirmation, or push-to-talk press."
                        } else {
                            "Enroll a voice profile or confirm with a tap, typed text, or push-to-talk press."
                        },
                    }
                }
            };
        }
    }

    SpeakerGateDecision::Allow
}
