//! Sleep-counting monotonic clock (`CLOCK_BOOTTIME` on Linux).
//!
//! Every security TTL in Ofo (`freshness_token`, confirmation challenges,
//! `file_ref` tokens, OTP lockouts, and pairing windows) MUST be measured
//! against an OS sleep-counting monotonic clock so system suspend cannot
//! pause expiry or extend token lifetimes.

use rustix::time::{ClockId, clock_gettime};

/// `freshness_token` validity window (30 seconds).
pub const FRESHNESS_TOKEN_TTL_MS: u64 = 30_000;
/// Proactive refresh threshold for `freshness_token` (20 seconds).
pub const FRESHNESS_TOKEN_REFRESH_MS: u64 = 20_000;
/// `ConfirmationRequest` challenge TTL (60 seconds).
pub const CONFIRMATION_CHALLENGE_TTL_MS: u64 = 60_000;
/// Maximum simultaneous pending challenges per Controller.
pub const MAX_PENDING_CHALLENGES_PER_CONTROLLER: usize = 3;
/// `file_ref` single-use token TTL (5 minutes).
pub const FILE_REF_TTL_MS: u64 = 300_000;
/// Single-flight Pairing Mode window (90 seconds).
pub const PAIRING_WINDOW_TTL_MS: u64 = 90_000;

/// Returns current monotonic time in milliseconds, including time spent suspended.
///
/// Backed by `CLOCK_BOOTTIME` via `rustix::time::clock_gettime`.
#[inline]
pub fn boottime_now_ms() -> u64 {
    let ts = clock_gettime(ClockId::Boottime);
    let secs = u64::try_from(ts.tv_sec).unwrap_or(0);
    let nanos = u64::try_from(ts.tv_nsec).unwrap_or(0);
    secs.saturating_mul(1_000).saturating_add(nanos / 1_000_000)
}

/// Sleep-counting timestamp in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BoottimeInstant(pub u64);

impl BoottimeInstant {
    /// Captures the current `CLOCK_BOOTTIME` instant.
    #[inline]
    pub fn now() -> Self {
        Self(boottime_now_ms())
    }

    /// Returns milliseconds elapsed since `self` (saturating at 0 if `now < self`).
    #[inline]
    pub fn elapsed_ms(self, now_ms: u64) -> u64 {
        now_ms.saturating_sub(self.0)
    }

    /// Returns `true` if `ttl_ms` has elapsed at `now_ms`.
    #[inline]
    pub fn is_expired(self, now_ms: u64, ttl_ms: u64) -> bool {
        self.elapsed_ms(now_ms) >= ttl_ms
    }

    /// Computes a deadline `ttl_ms` in the future.
    #[inline]
    pub fn deadline(self, ttl_ms: u64) -> u64 {
        self.0.saturating_add(ttl_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boottime_now_is_non_zero_and_non_decreasing() {
        let t1 = boottime_now_ms();
        let t2 = boottime_now_ms();
        assert!(t1 > 0);
        assert!(t2 >= t1);
    }

    #[test]
    fn boottime_instant_expiry_boundary() {
        let issued = BoottimeInstant(10_000);
        assert!(!issued.is_expired(39_999, FRESHNESS_TOKEN_TTL_MS));
        assert!(issued.is_expired(40_000, FRESHNESS_TOKEN_TTL_MS));
        assert!(issued.is_expired(45_000, FRESHNESS_TOKEN_TTL_MS));
        assert_eq!(issued.deadline(PAIRING_WINDOW_TTL_MS), 100_000);
    }
}
