//! OS-unlock-backed fresh local authorization gate.
//!
//! A Dart `bool` from `local_auth` is never trusted. Native Android Keystore
//! (`BiometricPrompt.CryptoObject`) / iOS Keychain (`LAContext`) unwraps a one-time 256-bit
//! challenge and delivers it directly to Rust (`ofo_complete_local_unlock` / JNI), which
//! verifies it in constant time and opens a short sleep-counting unlock window.

use std::sync::Arc;

use libofo_node::ClockSource;
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

/// Validity window for a fresh local unlock (sleep-counting `CLOCK_BOOTTIME` / `mach_continuous_time`).
pub const LOCAL_UNLOCK_WINDOW_MS: u64 = 120_000;

/// Holds the one-time unlock challenge and the sleep-counting unlock deadline.
pub struct LocalAuthGate {
    clock: Arc<dyn ClockSource>,
    pending_challenge: Zeroizing<[u8; 32]>,
    unlock_until_ms: Option<u64>,
}

impl LocalAuthGate {
    pub fn new(clock: Arc<dyn ClockSource>) -> Result<Self, String> {
        Ok(Self {
            clock,
            pending_challenge: new_challenge()?,
            unlock_until_ms: None,
        })
    }

    fn rotate_challenge(&mut self) -> Result<(), String> {
        self.pending_challenge = new_challenge()?;
        Ok(())
    }

    /// Starts an OS authentication request by rotating and returning a one-time challenge
    /// (lowercase hex) for native Keystore/Keychain wrapping.
    pub fn begin(&mut self) -> Result<String, String> {
        self.rotate_challenge()?;
        Ok(hex::encode(*self.pending_challenge))
    }

    /// Verifies a native-unwrapped one-time challenge in constant time and opens the
    /// sleep-counting unlock window. The challenge is rotated on every attempt (single use).
    pub fn complete(&mut self, token_hex: &str) -> Result<u64, String> {
        let trimmed = token_hex.trim();
        let decoded = hex::decode(trimmed).map_err(|_| "Invalid local unlock token.".to_owned())?;
        let candidate: [u8; 32] = decoded
            .as_slice()
            .try_into()
            .map_err(|_| "Invalid local unlock token.".to_owned())?;
        let matched = bool::from(candidate.ct_eq(&*self.pending_challenge));
        // Single-shot: rotate regardless of outcome so a token can never be replayed.
        self.rotate_challenge()?;
        if !matched {
            return Err("Fresh local unlock was not verified.".to_owned());
        }
        let until = self.clock.now_ms().saturating_add(LOCAL_UNLOCK_WINDOW_MS);
        self.unlock_until_ms = Some(until);
        Ok(LOCAL_UNLOCK_WINDOW_MS)
    }

    /// Remaining milliseconds in the fresh local unlock window (0 if locked or expired).
    pub fn remaining_ms(&self) -> u64 {
        match self.unlock_until_ms {
            Some(until) => until.saturating_sub(self.clock.now_ms()),
            None => 0,
        }
    }

    pub fn is_unlocked(&self) -> bool {
        self.remaining_ms() > 0
    }

    /// Fails closed unless the sleep-counting local unlock window is currently open.
    pub fn require_unlocked(&self) -> Result<(), String> {
        if self.is_unlocked() {
            Ok(())
        } else {
            Err("Fresh local unlock is required for this action. (code 11)".to_owned())
        }
    }

    /// Immediately clears the unlock window and rotates the challenge.
    pub fn lock(&mut self) -> Result<(), String> {
        self.unlock_until_ms = None;
        self.rotate_challenge()
    }
}

fn new_challenge() -> Result<Zeroizing<[u8; 32]>, String> {
    let mut challenge = Zeroizing::new([0u8; 32]);
    getrandom::getrandom(&mut *challenge)
        .map_err(|e| format!("CSPRNG failed while generating unlock challenge: {e}"))?;
    Ok(challenge)
}

#[cfg(test)]
mod tests {
    use libofo_node::ManualClockSource;

    use super::*;

    fn gate(clock: &Arc<ManualClockSource>) -> LocalAuthGate {
        LocalAuthGate::new(Arc::clone(clock) as Arc<dyn ClockSource>).unwrap()
    }

    #[test]
    fn unlock_requires_exact_one_time_token_and_expires_across_suspend() {
        let clock = Arc::new(ManualClockSource::new(1_000));
        let mut gate = gate(&clock);
        assert!(!gate.is_unlocked());
        assert!(gate.require_unlocked().is_err());

        let token = gate.begin().unwrap();
        assert_eq!(token.len(), 64);
        assert!(gate.complete("00").is_err());

        let token2 = gate.begin().unwrap();
        assert_ne!(token, token2);
        let window = gate.complete(&token2).unwrap();
        assert_eq!(window, LOCAL_UNLOCK_WINDOW_MS);
        assert!(gate.is_unlocked());
        assert_eq!(gate.remaining_ms(), LOCAL_UNLOCK_WINDOW_MS);

        clock.advance(30_000);
        assert_eq!(gate.remaining_ms(), LOCAL_UNLOCK_WINDOW_MS - 30_000);

        // Sleep/suspend jumps the sleep-counting clock past the deadline.
        clock.advance(LOCAL_UNLOCK_WINDOW_MS);
        assert!(!gate.is_unlocked());
        assert!(gate.require_unlocked().is_err());
    }

    #[test]
    fn completed_token_cannot_be_replayed_after_lock() {
        let clock = Arc::new(ManualClockSource::new(5_000));
        let mut gate = gate(&clock);
        let token = gate.begin().unwrap();
        gate.complete(&token).unwrap();
        gate.lock().unwrap();
        assert!(!gate.is_unlocked());

        // Replaying the previously accepted token must fail (challenge rotated).
        assert!(gate.complete(&token).is_err());
        assert!(!gate.is_unlocked());
    }

    #[test]
    fn concurrent_challenge_rotation_invalidates_earlier_token() {
        let clock = Arc::new(ManualClockSource::new(5_000));
        let mut gate = gate(&clock);
        let first = gate.begin().unwrap();
        let _second = gate.begin().unwrap();
        assert!(gate.complete(&first).is_err());
        assert!(!gate.is_unlocked());
    }
}
