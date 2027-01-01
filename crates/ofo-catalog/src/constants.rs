//! Shared capability argument names, bounds, and sentinel values used across
//! Controller, Target, daemon, and FFI crates.

/// Argument name carrying the requested duration for `device.ring`.
pub const DEVICE_RING_ARG_SECONDS: &str = "seconds";

/// Default `device.ring` duration when the user omits a duration.
pub const DEVICE_RING_DEFAULT_SECS: i64 = 20;

/// Minimum explicit timed `device.ring` duration in seconds.
pub const DEVICE_RING_MIN_SECS: i64 = 1;

/// Maximum `device.ring` duration in seconds.
pub const DEVICE_RING_MAX_SECS: i64 = 60;

/// Sentinel `seconds` value (`"ring once"`) meaning: play a sound file once to completion.
/// Ignored on synthesized-sound paths (which fall back to [`DEVICE_RING_DEFAULT_SECS`]).
pub const DEVICE_RING_FINISH_SENTINEL: i64 = 0;

/// Timeout override for `device.ring` in milliseconds (`60 s` max + `5 s` headroom).
pub const DEVICE_RING_TIMEOUT_MS: u32 = 65_000;
