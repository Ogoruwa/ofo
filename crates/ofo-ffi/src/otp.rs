//! Tier 3 Standard authenticator-app OTP verification glue for `ofo-ffi`.
//!
//! Core TOTP math, `SecretEnvelope`, and `SecretStore` live in `ofo_target::otp`.

use std::sync::Arc;

use libofo_node::{ClockSource, NodeError, OfoNode};
use ofo_target::{NodeId, OtpError, OtpVerifier};

pub use ofo_target::{SecretEnvelope, SecretStore, current_unix_secs, verify_totp_code};

/// Target-side Tier 3 Standard OTP verifier backed by `target.db` anti-replay/lockouts.
pub struct StandardOtpVerifier {
    node: Arc<OfoNode>,
    secrets: Arc<SecretStore>,
    clock: Arc<dyn ClockSource>,
    unix_secs_override: Option<u64>,
}

impl StandardOtpVerifier {
    pub fn new(node: Arc<OfoNode>, secrets: Arc<SecretStore>, clock: Arc<dyn ClockSource>) -> Self {
        Self {
            node,
            secrets,
            clock,
            unix_secs_override: None,
        }
    }

    #[cfg(test)]
    pub fn with_unix_secs_override(mut self, unix_secs: Option<u64>) -> Self {
        self.unix_secs_override = unix_secs;
        self
    }

    fn now_unix_secs(&self) -> u64 {
        self.unix_secs_override.unwrap_or_else(current_unix_secs)
    }
}

impl OtpVerifier for StandardOtpVerifier {
    fn verify_standard_otp(&self, controller: &NodeId, otp: &str) -> Result<(), OtpError> {
        let Some(target_db) = self.node.target_db() else {
            return Err(OtpError::Unavailable);
        };
        let now_boot = self.clock.now_ms();
        let state = target_db
            .get_otp_state(controller)
            .map_err(|_| OtpError::Unavailable)?;
        if state.manual_unlock_required {
            return Err(OtpError::LockedOut);
        }
        if let Some(until) = state.locked_until_boottime_ms
            && now_boot < until
        {
            return Err(OtpError::LockedOut);
        }
        let secret = match self.secrets.secret_for(controller) {
            Ok(Some(secret)) => secret,
            Ok(None) => return Err(OtpError::Unavailable),
            Err(_) => return Err(OtpError::Unavailable),
        };
        let Some(step) = verify_totp_code(&secret, otp, self.now_unix_secs()) else {
            let record = target_db
                .record_otp_failure(controller, now_boot)
                .map_err(|_| OtpError::Unavailable)?;
            if record.manual_unlock_required
                || record
                    .locked_until_boottime_ms
                    .is_some_and(|until| now_boot < until)
            {
                return Err(OtpError::LockedOut);
            }
            return Err(OtpError::BadOtp);
        };
        match target_db.record_otp_success(controller, step) {
            Ok(()) => Ok(()),
            Err(NodeError::InvalidArgument(_)) => {
                let record = target_db
                    .record_otp_failure(controller, now_boot)
                    .map_err(|_| OtpError::Unavailable)?;
                if record.manual_unlock_required
                    || record
                        .locked_until_boottime_ms
                        .is_some_and(|until| now_boot < until)
                {
                    Err(OtpError::LockedOut)
                } else {
                    Err(OtpError::BadOtp)
                }
            }
            Err(_) => Err(OtpError::Unavailable),
        }
    }

    fn verify_elevated_otp(&self, _controller: &NodeId, _otp: &str) -> Result<(), OtpError> {
        // Tier 4 Elevated OTP is exclusively verified by root-owned `ofo-elevate`.
        Err(OtpError::Unavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use libofo_node::{ManualClockSource, NodeMode};
    use ofo_target::otp::decode_base32;
    use ofo_target::{TOTP_PERIOD_SECS, totp_code_sha1};
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("ofo-otp-test-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        path
    }

    #[test]
    fn standard_verifier_enforces_anti_replay_and_lockout_and_never_verifies_elevated() {
        let dir = temp_dir("verify");
        let node = Arc::new(OfoNode::open(&dir, NodeMode::Target).unwrap());
        let store = Arc::new(SecretStore::open(&dir).unwrap());
        let controller = [0x33u8; 32];
        let enrollment = store.enroll(&controller, "controller-1").unwrap();
        let secret = decode_base32(&enrollment.secret_base32).unwrap();

        let now_unix = 1_700_000_000u64;
        let clock = Arc::new(ManualClockSource::new(10_000));
        let verifier = StandardOtpVerifier::new(
            Arc::clone(&node),
            Arc::clone(&store),
            Arc::clone(&clock) as Arc<dyn ClockSource>,
        )
        .with_unix_secs_override(Some(now_unix));
        let step = now_unix / TOTP_PERIOD_SECS;
        let code = totp_code_sha1(&secret, step).unwrap();
        assert_eq!(verifier.verify_standard_otp(&controller, &code), Ok(()));
        assert_eq!(
            verifier.verify_standard_otp(&controller, &code),
            Err(OtpError::BadOtp)
        );
        assert_eq!(
            verifier.verify_elevated_otp(&controller, &code),
            Err(OtpError::Unavailable)
        );

        for _ in 0..5 {
            let _ = verifier.verify_standard_otp(&controller, "000000");
        }
        assert_eq!(
            verifier.verify_standard_otp(&controller, "000000"),
            Err(OtpError::LockedOut)
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
