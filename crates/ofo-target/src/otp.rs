//! Tier 3 Standard authenticator-app OTP enrollment and verification (RFC 6238 TOTP).
//!
//! Uses RustCrypto `hmac` + `sha1` for HMAC-SHA1. Tier 4 Elevated OTP secrets are
//! strictly handled by root-owned `ofo-elevate` and are never read or verified here.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use data_encoding::BASE32_NOPAD;
use hmac::{Hmac, KeyInit, Mac};
use serde_json::json;
use sha1::Sha1;
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

/// TOTP period in seconds (RFC 6238 default).
pub const TOTP_PERIOD_SECS: u64 = 30;
/// TOTP digit count.
pub const TOTP_DIGITS: u32 = 6;
/// Generated Standard OTP secret length in bytes (160 bits, RFC 4226 recommended).
const STANDARD_SECRET_LEN: usize = 20;

/// Enrollment result returned once to the local owner for authenticator-app setup.
#[derive(Clone)]
pub struct OtpEnrollment {
    pub controller_display_id: String,
    pub secret_base32: String,
    pub otpauth_uri: String,
}

impl std::fmt::Debug for OtpEnrollment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OtpEnrollment")
            .field("controller_display_id", &self.controller_display_id)
            .field("secret_base32", &"[redacted]")
            .field("otpauth_uri", &"[redacted]")
            .finish()
    }
}

/// Computes a 6-digit RFC 6238 TOTP code for `time_step` using HMAC-SHA1.
pub fn totp_code_sha1(secret: &[u8], time_step: u64) -> Result<String, String> {
    let mut mac = Hmac::<Sha1>::new_from_slice(secret)
        .map_err(|_| "Invalid authenticator secret length.".to_owned())?;
    mac.update(&time_step.to_be_bytes());
    let tag = mac.finalize().into_bytes();
    let bytes = tag.as_slice();
    if bytes.len() < 20 {
        return Err("Authenticator HMAC output was truncated.".to_owned());
    }
    let offset = usize::from(bytes[19] & 0x0f);
    let binary = (u32::from(bytes[offset] & 0x7f) << 24)
        | (u32::from(bytes[offset + 1]) << 16)
        | (u32::from(bytes[offset + 2]) << 8)
        | u32::from(bytes[offset + 3]);
    let modulo = 10u32.pow(TOTP_DIGITS);
    Ok(format!(
        "{:0width$}",
        binary % modulo,
        width = TOTP_DIGITS as usize
    ))
}

/// Verifies `code` against `secret` within a ±1 time-step window.
///
/// Returns the matched time step so the caller can atomically persist anti-replay state
/// (`last_accepted_time_step` in `target.db`).
pub fn verify_totp_code(secret: &[u8], code: &str, now_unix_secs: u64) -> Option<u64> {
    let candidate = code.trim().as_bytes();
    if candidate.len() != TOTP_DIGITS as usize || !candidate.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let current_step = i64::try_from(now_unix_secs / TOTP_PERIOD_SECS).ok()?;
    for delta in [0i64, -1, 1] {
        let maybe_step = current_step.checked_add(delta)?;
        if maybe_step < 0 {
            continue;
        }
        let step = u64::try_from(maybe_step).ok()?;
        let Ok(expected) = totp_code_sha1(secret, step) else {
            continue;
        };
        if bool::from(expected.as_bytes().ct_eq(candidate)) {
            return Some(step);
        }
    }
    None
}

/// Current Unix timestamp in whole seconds (used only for TOTP time-step computation;
/// all security TTLs/lockouts use the sleep-counting clock).
pub fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn encode_base32(secret: &[u8]) -> String {
    BASE32_NOPAD.encode(secret).to_ascii_uppercase()
}

pub fn decode_base32(encoded: &str) -> Result<Zeroizing<Vec<u8>>, String> {
    let upper = encoded.trim().to_ascii_uppercase();
    let decoded = BASE32_NOPAD
        .decode(upper.as_bytes())
        .map_err(|_| "Invalid Base32 authenticator secret.".to_owned())?;
    Ok(Zeroizing::new(decoded))
}

/// Envelope-encryption hook for wrapping Tier 3 Standard OTP secrets at rest via
/// OS-native Keystore (Android AES-GCM) or Keychain (iOS) without hand-rolling a cipher.
pub trait SecretEnvelope: Send + Sync {
    fn wrap(&self, plaintext: &[u8]) -> Result<Vec<u8>, String>;
    fn unwrap(&self, ciphertext: &[u8]) -> Result<Zeroizing<Vec<u8>>, String>;
}

const ENVELOPE_FORMAT_V1: &str = "os_native_v1";

/// File-backed store for Tier 3 Standard OTP secrets (`0600` JSON keyed by controller hex).
///
/// When a [`SecretEnvelope`] is configured (Android Keystore / iOS Keychain), the serialized
/// secret map is wrapped before writing and unwrapped on load using a versioned envelope.
/// Without a platform envelope (e.g., Linux daemon / unit tests), the file remains owner-only
/// (`0600`) inside a `0700` data directory. Secrets are wiped from Ọfọ-owned memory buffers on drop.
pub struct SecretStore {
    path: PathBuf,
    envelope: Option<Arc<dyn SecretEnvelope>>,
    secrets: Mutex<BTreeMap<[u8; 32], Zeroizing<Vec<u8>>>>,
}

impl std::fmt::Debug for SecretStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SecretStore")
            .field("path", &self.path)
            .field("envelope_configured", &self.envelope.is_some())
            .finish_non_exhaustive()
    }
}

impl SecretStore {
    pub fn open(data_dir: &Path) -> Result<Self, String> {
        Self::open_internal(data_dir, None)
    }

    /// Opens the store backed by an OS-native envelope cipher (Android Keystore / iOS Keychain).
    pub fn open_with_envelope(
        data_dir: &Path,
        envelope: Arc<dyn SecretEnvelope>,
    ) -> Result<Self, String> {
        Self::open_internal(data_dir, Some(envelope))
    }

    fn open_internal(
        data_dir: &Path,
        envelope: Option<Arc<dyn SecretEnvelope>>,
    ) -> Result<Self, String> {
        let path = data_dir.join("standard_otp.secrets.json");
        let secrets = if path.exists() {
            load_store(&path, envelope.as_deref())?
        } else {
            BTreeMap::new()
        };
        let store = Self {
            path,
            envelope,
            secrets: Mutex::new(secrets),
        };
        // Migrate now, so plaintext does not linger until the next enrolment.
        if store.envelope.is_some() && store.path.exists() && !is_wrapped(&store.path)? {
            let secrets = store
                .secrets
                .lock()
                .map_err(|_| "OTP store mutex poisoned.".to_owned())?;
            store.persist_locked(&secrets)?;
        }
        Ok(store)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Generates and persists a fresh Tier 3 Standard secret for `controller_node_id`.
    pub fn enroll(
        &self,
        controller_node_id: &[u8; 32],
        controller_display_id: &str,
    ) -> Result<OtpEnrollment, String> {
        let mut secret = Zeroizing::new(vec![0u8; STANDARD_SECRET_LEN]);
        getrandom::getrandom(&mut secret)
            .map_err(|e| format!("CSPRNG failed while enrolling authenticator: {e}"))?;
        let secret_base32 = encode_base32(&secret);
        let issuer = "Ofo";
        let label = format!("{issuer}:{}", short_label(controller_display_id));
        let uri = format!(
            "otpauth://totp/{label}?secret={secret_base32}&issuer={issuer}&algorithm=SHA1&digits={TOTP_DIGITS}&period={TOTP_PERIOD_SECS}"
        );

        let mut guard = self
            .secrets
            .lock()
            .map_err(|_| "OTP secret store mutex poisoned".to_owned())?;
        guard.insert(*controller_node_id, secret);
        self.persist_locked(&guard)?;
        Ok(OtpEnrollment {
            controller_display_id: controller_display_id.to_owned(),
            secret_base32,
            otpauth_uri: uri,
        })
    }

    /// Removes any enrolled Standard secret for `controller_node_id` (e.g. on peer revocation).
    pub fn remove(&self, controller_node_id: &[u8; 32]) -> Result<(), String> {
        let mut guard = self
            .secrets
            .lock()
            .map_err(|_| "OTP secret store mutex poisoned".to_owned())?;
        if guard.remove(controller_node_id).is_some() {
            self.persist_locked(&guard)?;
        }
        Ok(())
    }

    pub fn is_enrolled(&self, controller_node_id: &[u8; 32]) -> Result<bool, String> {
        let guard = self
            .secrets
            .lock()
            .map_err(|_| "OTP secret store mutex poisoned".to_owned())?;
        Ok(guard.contains_key(controller_node_id))
    }

    pub fn secret_for(
        &self,
        controller_node_id: &[u8; 32],
    ) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
        let guard = self
            .secrets
            .lock()
            .map_err(|_| "OTP secret store mutex poisoned".to_owned())?;
        Ok(guard
            .get(controller_node_id)
            .map(|secret| Zeroizing::new(secret.to_vec())))
    }

    fn persist_locked(
        &self,
        secrets: &BTreeMap<[u8; 32], Zeroizing<Vec<u8>>>,
    ) -> Result<(), String> {
        let mut doc = serde_json::Map::new();
        for (node_id, secret) in secrets {
            let encoded = Zeroizing::new(encode_base32(secret));
            doc.insert(hex::encode(node_id), json!(encoded.as_str()));
        }
        let mut doc = serde_json::Value::Object(doc);
        let plaintext = serde_json::to_vec(&doc);
        wipe_strings(&mut doc);
        let plaintext = Zeroizing::new(
            plaintext.map_err(|e| format!("Failed to serialize OTP secret store: {e}"))?,
        );
        let serialized = if let Some(envelope) = &self.envelope {
            let wrapped = envelope.wrap(&plaintext)?;
            let wrapper = json!({
                "envelope": ENVELOPE_FORMAT_V1,
                "ciphertext": hex::encode(wrapped),
            });
            Zeroizing::new(
                serde_json::to_vec(&wrapper)
                    .map_err(|e| format!("Failed to serialize OTP envelope: {e}"))?,
            )
        } else {
            plaintext
        };
        let parent = self
            .path
            .parent()
            .ok_or_else(|| "OTP secret store path has no parent directory".to_owned())?;
        if !parent.exists() {
            fs::create_dir_all(parent).map_err(|e| format!("Failed to create data dir: {e}"))?;
            fs::set_permissions(parent, fs::Permissions::from_mode(0o700))
                .map_err(|e| format!("Failed to secure data dir: {e}"))?;
        }
        let mut nonce = [0u8; 8];
        getrandom::getrandom(&mut nonce)
            .map_err(|e| format!("CSPRNG failed for secret store temp name: {e}"))?;
        let tmp = parent.join(format!(
            ".standard_otp.secrets.tmp.{:016x}",
            u64::from_le_bytes(nonce)
        ));
        let write_res = (|| -> Result<(), String> {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&tmp)
                .map_err(|e| format!("Failed to open temporary OTP store: {e}"))?;
            use std::io::Write;
            file.write_all(&serialized)
                .map_err(|e| format!("Failed to write OTP secret store: {e}"))?;
            file.sync_all()
                .map_err(|e| format!("Failed to flush OTP secret store: {e}"))?;
            fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))
                .map_err(|e| format!("Failed to secure OTP secret store: {e}"))?;
            fs::rename(&tmp, &self.path)
                .map_err(|e| format!("Failed to install OTP secret store: {e}"))?;
            Ok(())
        })();
        if write_res.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        write_res
    }
}

fn is_wrapped(path: &Path) -> Result<bool, String> {
    let bytes = Zeroizing::new(
        fs::read(path).map_err(|e| format!("Failed to read OTP secret store: {e}"))?,
    );
    let mut value: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Failed to parse OTP secret store: {e}"))?;
    let wrapped = value.get("envelope").is_some();
    wipe_strings(&mut value);
    Ok(wrapped)
}

fn wipe_strings(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::String(s) => zeroize::Zeroize::zeroize(s),
        serde_json::Value::Array(items) => items.iter_mut().for_each(wipe_strings),
        serde_json::Value::Object(map) => map.values_mut().for_each(wipe_strings),
        _ => {}
    }
}

fn load_store(
    path: &Path,
    envelope: Option<&dyn SecretEnvelope>,
) -> Result<BTreeMap<[u8; 32], Zeroizing<Vec<u8>>>, String> {
    let meta = fs::metadata(path).map_err(|e| format!("Failed to stat OTP store: {e}"))?;
    let mode = meta.permissions().mode() & 0o777;
    if mode & 0o077 != 0 {
        return Err(format!(
            "OTP secret store {} has unsafe permissions {mode:04o}",
            path.display()
        ));
    }
    let bytes = Zeroizing::new(
        fs::read(path).map_err(|e| format!("Failed to read OTP secret store: {e}"))?,
    );
    let mut outer: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Failed to parse OTP secret store: {e}"))?;
    let Some(outer_obj) = outer.as_object() else {
        return Err("OTP secret store root must be a JSON object.".to_owned());
    };

    let inner_bytes;
    let mut obj = if let Some(kind) = outer_obj.get("envelope").and_then(|v| v.as_str()) {
        if kind != ENVELOPE_FORMAT_V1 {
            return Err(format!("Unsupported OTP secret store envelope `{kind}`."));
        }
        let Some(env) = envelope else {
            return Err(
                "OTP secret store is envelope-encrypted, but no OS envelope provider is available."
                    .to_owned(),
            );
        };
        let ct_hex = outer_obj
            .get("ciphertext")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "Envelope-encrypted OTP store is missing ciphertext.".to_owned())?;
        let ct = hex::decode(ct_hex)
            .map_err(|_| "Envelope-encrypted OTP store has invalid ciphertext hex.".to_owned())?;
        inner_bytes = env.unwrap(&ct)?;
        let mut inner: serde_json::Value = serde_json::from_slice(&inner_bytes)
            .map_err(|e| format!("Failed to parse unwrapped OTP secret store: {e}"))?;
        let object = inner.as_object().cloned();
        wipe_strings(&mut inner);
        object.ok_or_else(|| "Unwrapped OTP secret store root must be a JSON object.".to_owned())?
    } else {
        outer_obj.clone()
    };

    let mut out = BTreeMap::new();
    for (key, val) in &obj {
        let raw_id =
            hex::decode(key).map_err(|_| "Invalid controller id in OTP store.".to_owned())?;
        let node_id: [u8; 32] = raw_id
            .as_slice()
            .try_into()
            .map_err(|_| "Controller id in OTP store must be 32 bytes.".to_owned())?;
        let encoded = val
            .as_str()
            .ok_or_else(|| "OTP secret entry must be a Base32 string.".to_owned())?;
        out.insert(node_id, decode_base32(encoded)?);
    }
    obj.values_mut().for_each(wipe_strings);
    wipe_strings(&mut outer);
    Ok(out)
}

fn short_label(display_id: &str) -> String {
    let chars: Vec<char> = display_id.chars().collect();
    if chars.len() <= 9 {
        display_id.to_owned()
    } else {
        format!(
            "{}\u{2026}{}",
            chars[..4].iter().collect::<String>(),
            chars[chars.len() - 4..].iter().collect::<String>()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "ofo-target-otp-test-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        path
    }

    #[test]
    fn rfc6238_sha1_totp_vectors_match_last_six_digits() {
        let secret = b"12345678901234567890";
        let vectors = [
            (59u64, "287082"),
            (1_111_111_109, "081804"),
            (1_111_111_111, "050471"),
            (1_234_567_890, "005924"),
            (2_000_000_000, "279037"),
            (20_000_000_000, "353130"),
        ];
        for (time, expected) in vectors {
            let step = time / TOTP_PERIOD_SECS;
            assert_eq!(totp_code_sha1(secret, step).unwrap(), expected);
            assert_eq!(verify_totp_code(secret, expected, time), Some(step));
        }
        assert_eq!(verify_totp_code(secret, "000000", 59), None);
        assert_eq!(verify_totp_code(secret, "abc", 59), None);
    }

    #[test]
    fn enrollment_store_is_0600_round_trips_and_removes() {
        let dir = temp_dir("store");
        let store = SecretStore::open(&dir).unwrap();
        let controller = [0xAAu8; 32];
        let enrollment = store
            .enroll(&controller, "2unwieutcqgswg2zvzjotlxiyk7hfiktnx2y4su")
            .unwrap();
        assert!(
            enrollment
                .otpauth_uri
                .starts_with("otpauth://totp/Ofo:2unw")
        );
        assert_eq!(enrollment.secret_base32.len(), 32);
        let mode = fs::metadata(store.path()).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert!(store.is_enrolled(&controller).unwrap());

        let reopened = SecretStore::open(&dir).unwrap();
        assert!(reopened.is_enrolled(&controller).unwrap());
        assert_eq!(
            reopened.secret_for(&controller).unwrap().unwrap().len(),
            STANDARD_SECRET_LEN
        );
        reopened.remove(&controller).unwrap();
        assert!(!reopened.is_enrolled(&controller).unwrap());
        let _ = fs::remove_dir_all(&dir);
    }

    struct MockEnvelope;

    impl SecretEnvelope for MockEnvelope {
        fn wrap(&self, plaintext: &[u8]) -> Result<Vec<u8>, String> {
            Ok(plaintext.iter().map(|b| b ^ 0xA5).collect())
        }

        fn unwrap(&self, ciphertext: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
            Ok(Zeroizing::new(
                ciphertext.iter().map(|b| b ^ 0xA5).collect(),
            ))
        }
    }

    #[test]
    fn plaintext_store_is_wrapped_as_soon_as_a_provider_opens_it() {
        let dir = temp_dir("envelope-migrate");
        let controller = [0xCCu8; 32];
        SecretStore::open(&dir)
            .unwrap()
            .enroll(&controller, "controller-plain")
            .unwrap();

        let store = SecretStore::open_with_envelope(&dir, Arc::new(MockEnvelope)).unwrap();
        let on_disk = fs::read_to_string(store.path()).unwrap();
        assert!(on_disk.contains(ENVELOPE_FORMAT_V1));
        assert!(store.is_enrolled(&controller).unwrap());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn envelope_store_wraps_at_rest_and_rejects_unwrapped_open() {
        let dir = temp_dir("envelope");
        let env: Arc<dyn SecretEnvelope> = Arc::new(MockEnvelope);
        let store = SecretStore::open_with_envelope(&dir, Arc::clone(&env)).unwrap();
        let controller = [0xBBu8; 32];
        let enrollment = store.enroll(&controller, "controller-env").unwrap();

        let on_disk = fs::read_to_string(store.path()).unwrap();
        assert!(on_disk.contains(ENVELOPE_FORMAT_V1));
        assert!(!on_disk.contains(&enrollment.secret_base32));

        assert!(SecretStore::open(&dir).is_err());

        let reopened = SecretStore::open_with_envelope(&dir, env).unwrap();
        assert!(reopened.is_enrolled(&controller).unwrap());
        let _ = fs::remove_dir_all(&dir);
    }
}
