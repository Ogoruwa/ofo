//! User-tunable limits (`<data_dir>/settings.json`, `0600`).
//!
//! Only values that trade convenience against resources belong here. Security values
//! (TTLs, rate limits, handshake caps, pairing window, auth) stay compile-time constants.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::ops::RangeInclusive;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use serde_json::{Value, json};

use crate::clock::{
    DEFAULT_KEEPALIVE_INTERVAL_MS, DEFAULT_KILL_ACK_TIMEOUT_MS, DEFAULT_SESSION_IDLE_TIMEOUT_MS,
};
use crate::error::NodeError;

const SETTINGS_NAME: &str = "settings.json";

/// At least 2, so Kill can always open its parallel session.
pub const MAX_SESSIONS_PER_CONTROLLER_RANGE: RangeInclusive<u64> = 2..=8;
pub const SESSION_IDLE_TIMEOUT_MS_RANGE: RangeInclusive<u64> = 60_000..=120_000;
pub const KEEPALIVE_INTERVAL_MS_RANGE: RangeInclusive<u64> = 15_000..=20_000;
pub const KILL_ACK_TIMEOUT_MS_RANGE: RangeInclusive<u64> = 500..=2_000;
/// `0` selects automatic per-device thread count (`(cores / 2).clamp(1, 4)`).
pub const VOICE_NUM_THREADS_RANGE: RangeInclusive<u64> = 0..=8;
/// `0` = emergency local Halt requires no local auth (default); `1` = require fresh local auth.
pub const REQUIRE_AUTH_FOR_LOCAL_HALT_RANGE: RangeInclusive<u64> = 0..=1;
/// Foreground peer reachability probe interval in seconds (`1..=60`, default `10`).
pub const PEER_PROBE_INTERVAL_SECS_RANGE: RangeInclusive<u64> = 1..=60;
pub const DEFAULT_PEER_PROBE_INTERVAL_SECS: u64 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeSettings {
    pub max_sessions_per_controller: u64,
    pub session_idle_timeout_ms: u64,
    pub keepalive_interval_ms: u64,
    pub kill_ack_timeout_ms: u64,
    pub voice_num_threads: u64,
    pub require_auth_for_local_halt: u64,
    pub peer_probe_interval_secs: u64,
}

impl Default for NodeSettings {
    fn default() -> Self {
        Self {
            max_sessions_per_controller: 4,
            session_idle_timeout_ms: DEFAULT_SESSION_IDLE_TIMEOUT_MS,
            keepalive_interval_ms: DEFAULT_KEEPALIVE_INTERVAL_MS,
            kill_ack_timeout_ms: DEFAULT_KILL_ACK_TIMEOUT_MS,
            voice_num_threads: 0,
            require_auth_for_local_halt: 0,
            peer_probe_interval_secs: DEFAULT_PEER_PROBE_INTERVAL_SECS,
        }
    }
}

impl NodeSettings {
    /// `(name, value, allowed range)` for every setting, so a UI can build its controls.
    pub fn fields(&self) -> [(&'static str, u64, RangeInclusive<u64>); 7] {
        [
            (
                "max_sessions_per_controller",
                self.max_sessions_per_controller,
                MAX_SESSIONS_PER_CONTROLLER_RANGE,
            ),
            (
                "session_idle_timeout_ms",
                self.session_idle_timeout_ms,
                SESSION_IDLE_TIMEOUT_MS_RANGE,
            ),
            (
                "keepalive_interval_ms",
                self.keepalive_interval_ms,
                KEEPALIVE_INTERVAL_MS_RANGE,
            ),
            (
                "kill_ack_timeout_ms",
                self.kill_ack_timeout_ms,
                KILL_ACK_TIMEOUT_MS_RANGE,
            ),
            (
                "voice_num_threads",
                self.voice_num_threads,
                VOICE_NUM_THREADS_RANGE,
            ),
            (
                "require_auth_for_local_halt",
                self.require_auth_for_local_halt,
                REQUIRE_AUTH_FOR_LOCAL_HALT_RANGE,
            ),
            (
                "peer_probe_interval_secs",
                self.peer_probe_interval_secs,
                PEER_PROBE_INTERVAL_SECS_RANGE,
            ),
        ]
    }

    /// Sets one value by name, refusing unknown names and out-of-range values.
    pub fn set(&mut self, name: &str, value: u64) -> Result<(), NodeError> {
        let Some((_, _, range)) = self.fields().into_iter().find(|f| f.0 == name) else {
            return Err(NodeError::InvalidArgument(format!(
                "unknown setting `{name}`"
            )));
        };
        if !range.contains(&value) {
            return Err(NodeError::InvalidArgument(format!(
                "`{name}` must be between {} and {}",
                range.start(),
                range.end()
            )));
        }
        match name {
            "max_sessions_per_controller" => self.max_sessions_per_controller = value,
            "session_idle_timeout_ms" => self.session_idle_timeout_ms = value,
            "keepalive_interval_ms" => self.keepalive_interval_ms = value,
            "voice_num_threads" => self.voice_num_threads = value,
            "require_auth_for_local_halt" => self.require_auth_for_local_halt = value,
            "peer_probe_interval_secs" => self.peer_probe_interval_secs = value,
            _ => self.kill_ack_timeout_ms = value,
        }
        Ok(())
    }

    /// Loads saved values. A missing, unreadable or invalid entry keeps its default.
    pub fn load(data_dir: &Path) -> Self {
        let mut settings = Self::default();
        let saved: Option<Value> = fs::read(data_dir.join(SETTINGS_NAME))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok());
        if let Some(Value::Object(map)) = saved {
            for (name, value) in map {
                if let Some(v) = value.as_u64() {
                    let _ = settings.set(&name, v);
                }
            }
        }
        settings
    }

    pub fn save(&self, data_dir: &Path) -> Result<(), NodeError> {
        let path = data_dir.join(SETTINGS_NAME);
        let tmp = data_dir.join(format!(".{SETTINGS_NAME}.tmp"));
        let body = json!({
            "max_sessions_per_controller": self.max_sessions_per_controller,
            "session_idle_timeout_ms": self.session_idle_timeout_ms,
            "keepalive_interval_ms": self.keepalive_interval_ms,
            "kill_ack_timeout_ms": self.kill_ack_timeout_ms,
            "voice_num_threads": self.voice_num_threads,
            "require_auth_for_local_halt": self.require_auth_for_local_halt,
            "peer_probe_interval_secs": self.peer_probe_interval_secs,
        });
        let _ = fs::remove_file(&tmp);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(body.to_string().as_bytes())?;
        file.sync_all()?;
        fs::rename(&tmp, path)?;
        Ok(())
    }
}
