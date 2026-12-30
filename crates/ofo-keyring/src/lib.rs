//! Cross-platform OS-native secret enveloping for Ọfọ (`Android Keystore`, `iOS Keychain`,
//! and desktop OS keyrings).
//!
//! Desktop stores (no `keyutils` fallback):
//! - **Linux:** Secret Service over D-Bus (`zbus-secret-service-keyring-store`).
//!   - *Same-UID processes:* can read/modify unlocked Secret Service entries unless the
//!     collection is locked.
//!   - *No logged-in session / headless:* Secret Service is unavailable; rollback protection
//!     is reported unavailable and retries work without restarting once unlocked.
//! - **macOS:** Keychain (`apple-native-keyring-store`).
//!   - *Same-UID processes:* depends on code-signing identity and Keychain ACLs.
//!   - *No logged-in session / headless:* Keychain may be locked until the user logs in.
//! - **Windows:** Credential Manager (`windows-native-keyring-store`, non-roaming local store
//!   via `keyring`).
//!   - *Same-UID processes:* any process running as the same user can read/modify credentials.
//!   - *No logged-in session / headless:* service accounts without a user profile lack a
//!     user credential store.

use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use chacha20poly1305::{
    ChaCha20Poly1305, Nonce,
    aead::{Aead, Generate, Key, KeyInit},
};
use keyring_core::api::CredentialStoreApi;

pub use ofo_target::{OtpEnrollment, SecretEnvelope, SecretStore};
pub use zeroize::Zeroizing;

const NONCE_LEN: usize = 12;
const KEY_LEN: usize = 32;

static PROCESS_ENVELOPE: OnceLock<Arc<dyn SecretEnvelope>> = OnceLock::new();

type StoreResult = Result<Arc<dyn CredentialStoreApi + Send + Sync>, String>;

fn open_platform_store() -> StoreResult {
    #[cfg(target_os = "linux")]
    {
        let store = zbus_secret_service_keyring_store::Store::new()
            .map_err(|e| format!("Secret Service unavailable: {e}"))?;
        Ok(store)
    }
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        let store = apple_native_keyring_store::keychain::Store::new()
            .map_err(|e| format!("Apple Keychain unavailable: {e}"))?;
        Ok(store)
    }
    #[cfg(target_os = "windows")]
    {
        let store = windows_native_keyring_store::Store::new()
            .map_err(|e| format!("Windows Credential Manager unavailable: {e}"))?;
        Ok(store)
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "ios",
        target_os = "windows"
    )))]
    {
        Err("no desktop OS keyring store on this platform".to_owned())
    }
}

/// Reconnectable credential store wrapper: drops and reopens the underlying OS store
/// whenever a call fails (other than `NoEntry`), so retries succeed without restarting.
struct ReconnectStore {
    cached: Mutex<Option<Arc<dyn CredentialStoreApi + Send + Sync>>>,
    opener: fn() -> StoreResult,
}

impl ReconnectStore {
    const fn new(opener: fn() -> StoreResult) -> Self {
        Self {
            cached: Mutex::new(None),
            opener,
        }
    }

    fn get_or_open(&self) -> StoreResult {
        let mut guard = self.cached.lock().expect("keyring store mutex poisoned");
        if let Some(store) = guard.as_ref() {
            return Ok(Arc::clone(store));
        }
        let store = (self.opener)()?;
        *guard = Some(Arc::clone(&store));
        Ok(store)
    }

    fn reset(&self) {
        *self.cached.lock().expect("keyring store mutex poisoned") = None;
    }

    fn get_secret(&self, service: &str, account: &str) -> SlotLoad {
        let store = match self.get_or_open() {
            Ok(s) => s,
            Err(err) => return SlotLoad::Unavailable(err),
        };
        let entry = match store.build(service, account, None) {
            Ok(e) => e,
            Err(err) => {
                self.reset();
                return SlotLoad::Unavailable(format!("failed to open keyring entry: {err}"));
            }
        };
        match entry.get_secret() {
            Ok(bytes) => SlotLoad::Found(Zeroizing::new(bytes)),
            Err(keyring_core::Error::NoEntry) => SlotLoad::NotFound,
            Err(err) => {
                self.reset();
                SlotLoad::Unavailable(format!("OS keyring unavailable: {err}"))
            }
        }
    }

    fn set_secret(&self, service: &str, account: &str, bytes: &[u8]) -> Result<(), String> {
        let store = self.get_or_open()?;
        let entry = store.build(service, account, None).map_err(|e| {
            self.reset();
            format!("failed to open keyring entry: {e}")
        })?;
        entry.set_secret(bytes).map_err(|e| {
            self.reset();
            format!("failed to write keyring entry: {e}")
        })
    }
}

static PLATFORM_STORE: ReconnectStore = ReconnectStore::new(open_platform_store);

/// Cross-platform OS-keyring-backed [`SecretEnvelope`] using `ChaCha20Poly1305`.
///
/// Stores a random 32-byte wrapping key in the host OS keyring (`keyring-core` with the
/// per-OS store crate) and encrypts each payload with a fresh random 12-byte nonce prepended
/// to the ciphertext.
pub struct KeyringEnvelope {
    service: String,
    account: String,
}

impl KeyringEnvelope {
    pub fn new(service: impl Into<String>, account: impl Into<String>) -> Self {
        Self {
            service: service.into(),
            account: account.into(),
        }
    }

    fn load_or_create_key(&self) -> Result<Zeroizing<[u8; KEY_LEN]>, String> {
        match PLATFORM_STORE.get_secret(&self.service, &self.account) {
            SlotLoad::Found(bytes) => {
                let mut key = Zeroizing::new([0u8; KEY_LEN]);
                if bytes.len() != KEY_LEN {
                    return Err(format!(
                        "OS keyring wrapping key has invalid length {} (expected {KEY_LEN})",
                        bytes.len()
                    ));
                }
                key.copy_from_slice(&bytes);
                Ok(key)
            }
            SlotLoad::NotFound => {
                let generated = Key::<ChaCha20Poly1305>::generate();
                let mut key = Zeroizing::new([0u8; KEY_LEN]);
                key.copy_from_slice(generated.as_slice());
                PLATFORM_STORE.set_secret(&self.service, &self.account, &*key)?;
                Ok(key)
            }
            SlotLoad::Unavailable(err) => Err(err),
        }
    }
}

impl SecretEnvelope for KeyringEnvelope {
    fn wrap(&self, plaintext: &[u8]) -> Result<Vec<u8>, String> {
        let key_bytes = self.load_or_create_key()?;
        let cipher = ChaCha20Poly1305::new(&Key::<ChaCha20Poly1305>::from(*key_bytes));
        let nonce = Nonce::generate();
        let ciphertext = cipher
            .encrypt(&nonce, plaintext)
            .map_err(|_| "failed to encrypt secret payload".to_owned())?;
        let mut out = Vec::with_capacity(NONCE_LEN + ciphertext.len());
        out.extend_from_slice(nonce.as_slice());
        out.extend_from_slice(&ciphertext);
        Ok(out)
    }

    fn unwrap(&self, ciphertext: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
        if ciphertext.len() < NONCE_LEN {
            return Err("corrupt: encrypted secret payload is truncated".to_owned());
        }
        let key_bytes = match PLATFORM_STORE.get_secret(&self.service, &self.account) {
            SlotLoad::Found(b) => b,
            SlotLoad::NotFound => {
                return Err("OS keyring unavailable: wrapping key entry not found".to_owned());
            }
            SlotLoad::Unavailable(err) => return Err(err),
        };
        let key_arr = Zeroizing::new(<[u8; KEY_LEN]>::try_from(key_bytes.as_slice()).map_err(
            |_| {
                format!(
                    "OS keyring wrapping key has invalid length {} (expected {KEY_LEN})",
                    key_bytes.len()
                )
            },
        )?);
        let cipher = ChaCha20Poly1305::new(&Key::<ChaCha20Poly1305>::from(*key_arr));
        let (nonce_bytes, body) = ciphertext.split_at(NONCE_LEN);
        let nonce_arr = <[u8; NONCE_LEN]>::try_from(nonce_bytes)
            .map_err(|_| "corrupt: encrypted secret payload nonce has invalid length".to_owned())?;
        let nonce = Nonce::from(nonce_arr);
        let plaintext = cipher
            .decrypt(&nonce, body)
            .map_err(|_| "corrupt: failed to decrypt secret payload".to_owned())?;
        Ok(Zeroizing::new(plaintext))
    }
}

/// Result of reading a secret slot directly from the OS keyring.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlotLoad {
    Found(Zeroizing<Vec<u8>>),
    NotFound,
    Unavailable(String),
}

/// Direct OS-keyring entry for small rollback-sensitive state (such as the node-scoped
/// audit tip anchor), stored outside `<data_dir>`.
///
/// Reconnects through `keyring-core` when a call fails so retries succeed without restarting.
pub struct KeyringSecretSlot {
    service: String,
    account: String,
}

impl KeyringSecretSlot {
    pub fn new(service: impl Into<String>, account: impl Into<String>) -> Self {
        Self {
            service: service.into(),
            account: account.into(),
        }
    }

    /// Creates a node-scoped audit tip anchor slot so two nodes or data directories under
    /// the same OS user never overwrite each other.
    ///
    /// `node_display_id` is the full 52-char Base32 node ID (from `derive_node_id`).
    pub fn for_node_audit_tip(service: &str, node_display_id: &str) -> Self {
        Self::new(service, format!("audit-tip:{node_display_id}"))
    }

    pub fn load(&self) -> SlotLoad {
        PLATFORM_STORE.get_secret(&self.service, &self.account)
    }

    pub fn store(&self, bytes: &[u8]) -> Result<(), String> {
        PLATFORM_STORE.set_secret(&self.service, &self.account, bytes)
    }
}

/// Registers the default OS-keyring-backed [`KeyringEnvelope`] as the process-wide envelope.
///
/// Verifies that the host OS keyring is reachable by creating/loading the wrapping key
/// before registering, so headless environments without a keyring daemon fail cleanly.
pub fn register_default_desktop_envelope(service: &str, account: &str) -> Result<bool, String> {
    if PROCESS_ENVELOPE.get().is_some() {
        return Ok(false);
    }
    let envelope = KeyringEnvelope::new(service, account);
    let _ = envelope.load_or_create_key()?;
    Ok(register_process_envelope(Arc::new(envelope)))
}

/// Registers the process-wide OS-native secret envelope before opening stores.
///
/// First provider wins. Used by Android JNI (`OfoOziKeystoreEnvelope`), iOS Swift
/// (`OfoOziKeychainEnvelope`), and future desktop OS keyring backends.
pub fn register_process_envelope(envelope: Arc<dyn SecretEnvelope>) -> bool {
    PROCESS_ENVELOPE.set(envelope).is_ok()
}

/// Returns the currently registered OS-native secret envelope, if any.
pub fn default_envelope() -> Option<Arc<dyn SecretEnvelope>> {
    PROCESS_ENVELOPE.get().cloned()
}

/// Opens `<data_dir>/standard_otp.secrets.json` wrapped with [`default_envelope`] when a
/// platform envelope is registered, or owner-only `0600` otherwise.
///
/// When a platform envelope is registered later, any existing plaintext `0600` file is
/// automatically migrated to the wrapped format on open.
pub fn open_secret_store(data_dir: &Path) -> Result<SecretStore, String> {
    match default_envelope() {
        Some(env) => SecretStore::open_with_envelope(data_dir, env),
        None => SecretStore::open(data_dir),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use zeroize::Zeroizing;

    struct TestEnvelope;

    impl SecretEnvelope for TestEnvelope {
        fn wrap(&self, plaintext: &[u8]) -> Result<Vec<u8>, String> {
            Ok(plaintext.iter().map(|b| b ^ 0x5A).collect())
        }

        fn unwrap(&self, ciphertext: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
            Ok(Zeroizing::new(
                ciphertext.iter().map(|b| b ^ 0x5A).collect(),
            ))
        }
    }

    #[test]
    fn open_secret_store_uses_registered_envelope_when_present() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let _ = register_process_envelope(Arc::new(TestEnvelope));
        let store = open_secret_store(dir.path()).unwrap();
        let enrolled = store.enroll(&[0x11u8; 32], "peer-1").unwrap();
        let raw = std::fs::read_to_string(store.path()).unwrap();
        assert!(raw.contains("os_native_v1"));
        assert!(!raw.contains(&enrolled.secret_base32));
    }

    #[test]
    fn reconnect_store_recovers_after_unavailable_without_restart() {
        use std::sync::atomic::{AtomicBool, Ordering};
        static AVAILABLE: AtomicBool = AtomicBool::new(false);

        fn flaky_open() -> StoreResult {
            if !AVAILABLE.load(Ordering::SeqCst) {
                return Err("keyring unavailable".to_owned());
            }
            Ok(keyring_core::mock::Store::new().map_err(|e| format!("mock store failed: {e}"))?)
        }

        let store = ReconnectStore::new(flaky_open);
        assert!(matches!(
            store.get_secret("org.ofo.ofod", "audit-tip:test"),
            SlotLoad::Unavailable(_)
        ));
        assert!(
            store
                .set_secret("org.ofo.ofod", "audit-tip:test", b"v1")
                .is_err()
        );

        // Store becomes available without restarting the process.
        AVAILABLE.store(true, Ordering::SeqCst);
        store
            .set_secret("org.ofo.ofod", "audit-tip:test", b"v1")
            .unwrap();
        assert_eq!(
            store.get_secret("org.ofo.ofod", "audit-tip:test"),
            SlotLoad::Found(Zeroizing::new(b"v1".to_vec()))
        );
    }
}
