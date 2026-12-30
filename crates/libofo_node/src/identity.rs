//! Node cryptographic identity and `0600` keyfile keystore.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use ofo_proto::{HandshakePattern, derive_node_id};
use snow::params::DHChoice;
use snow::resolvers::{CryptoResolver, DefaultResolver};
use zeroize::{Zeroize, Zeroizing};

use crate::error::NodeError;

const KEYFILE_NAME: &str = "node.key";
const KEYFILE_MAGIC: &[u8; 4] = b"OFOK";
const KEYFILE_WRAPPED_MAGIC: &[u8; 4] = b"OFOE";
const KEYFILE_VERSION: u8 = 0x01;
const KEYFILE_LEN: usize = 4 + 1 + 32 + 32;

/// Optional OS-native secret envelope for encrypting `<data_dir>/node.key` at rest.
///
/// Implemented by host layers (`ofo-keyring` on desktop, Android Keystore / iOS Keychain
/// callbacks on mobile) so `libofo_node` stays free of platform keyring dependencies.
pub trait NodeKeyEnvelope: Send + Sync {
    fn wrap(&self, plaintext: &[u8]) -> Result<Vec<u8>, String>;
    fn unwrap(&self, ciphertext: &[u8]) -> Result<Zeroizing<Vec<u8>>, String>;
}

/// Static X25519 node identity (`node_id` + keypair).
///
/// The private key is held in `Zeroizing<[u8; 32]>` so it is wiped from RAM
/// automatically when dropped.
#[derive(Clone)]
pub struct NodeIdentity {
    private_key: Zeroizing<[u8; 32]>,
    public_key: [u8; 32],
    node_id: [u8; 32],
    display_id: String,
}

impl std::fmt::Debug for NodeIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NodeIdentity")
            .field("display_id", &self.display_id)
            .field("public_key", &self.public_key)
            .finish_non_exhaustive()
    }
}

impl NodeIdentity {
    /// Generates a fresh static X25519 identity using `snow::Builder`.
    pub fn generate() -> Result<Self, NodeError> {
        let mut kp = snow::Builder::new(HandshakePattern::Ik.noise_params()).generate_keypair()?;
        let mut priv_arr = Zeroizing::new([0u8; 32]);
        let pub_arr: [u8; 32] = kp
            .public
            .as_slice()
            .try_into()
            .map_err(|_| NodeError::Keystore("unexpected X25519 public key length".into()))?;
        let priv_slice: &[u8; 32] = kp
            .private
            .as_slice()
            .try_into()
            .map_err(|_| NodeError::Keystore("unexpected X25519 private key length".into()))?;
        priv_arr.copy_from_slice(priv_slice);
        kp.private.zeroize();

        Ok(Self::from_parts(priv_arr, pub_arr))
    }

    /// Reconstructs a `NodeIdentity` from a validated private/public keypair.
    pub fn from_keypair(
        private_key: Zeroizing<[u8; 32]>,
        public_key: [u8; 32],
    ) -> Result<Self, NodeError> {
        verify_x25519_pair(&private_key, &public_key)?;
        Ok(Self::from_parts(private_key, public_key))
    }

    fn from_parts(private_key: Zeroizing<[u8; 32]>, public_key: [u8; 32]) -> Self {
        let (node_id, display_id) = derive_node_id(&public_key);
        Self {
            private_key,
            public_key,
            node_id,
            display_id,
        }
    }

    /// Returns the 32-byte BLAKE3-derived `node_id`.
    pub const fn node_id(&self) -> &[u8; 32] {
        &self.node_id
    }

    /// Returns the lowercase unpadded Base32 `node_id` display string.
    pub fn display_id(&self) -> &str {
        &self.display_id
    }

    /// Returns the 32-byte X25519 static public key.
    pub const fn public_key(&self) -> &[u8; 32] {
        &self.public_key
    }

    /// Returns the 32-byte X25519 static private key.
    pub fn private_key(&self) -> &[u8; 32] {
        &self.private_key
    }
}

fn verify_x25519_pair(private: &[u8; 32], public: &[u8; 32]) -> Result<(), NodeError> {
    let mut dh = DefaultResolver
        .resolve_dh(&DHChoice::Curve25519)
        .ok_or_else(|| NodeError::Keystore("Curve25519 resolver unavailable".into()))?;
    dh.set(private);
    if dh.pubkey() != public {
        return Err(NodeError::Keystore(
            "stored public key does not match private key".into(),
        ));
    }
    Ok(())
}

/// Ensures `dir` exists with `0700` permissions (never group/world-accessible).
pub fn ensure_secure_dir(dir: &Path) -> Result<(), NodeError> {
    if !dir.exists() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    let meta = fs::metadata(dir)?;
    if !meta.is_dir() {
        return Err(NodeError::Keystore(format!(
            "{} is not a directory",
            dir.display()
        )));
    }
    let mode = meta.permissions().mode() & 0o777;
    if mode & 0o077 != 0 {
        return Err(NodeError::UnsafePermissions {
            path: dir.display().to_string(),
            mode,
        });
    }
    Ok(())
}

/// Enforces that an existing regular file has mode `0600` (owner read/write only).
pub fn check_file_mode_0600(path: &Path) -> Result<(), NodeError> {
    let meta = fs::metadata(path)?;
    let mode = meta.permissions().mode() & 0o777;
    if mode != 0o600 {
        return Err(NodeError::UnsafePermissions {
            path: path.display().to_string(),
            mode,
        });
    }
    Ok(())
}

/// Local `0600` keyfile keystore storing the node's static X25519 keypair.
#[derive(Debug, Clone)]
pub struct Keystore {
    key_path: PathBuf,
}

impl Keystore {
    /// Returns a keystore bound to `<data_dir>/node.key`.
    pub fn for_data_dir(data_dir: &Path) -> Self {
        Self {
            key_path: data_dir.join(KEYFILE_NAME),
        }
    }

    pub fn key_path(&self) -> &Path {
        &self.key_path
    }

    /// Loads an existing identity or generates and atomically persists a new one
    /// using owner-only `0600` plaintext storage.
    pub fn load_or_generate(&self) -> Result<NodeIdentity, NodeError> {
        self.load_or_generate_with_envelope(None)
    }

    /// Loads or generates `<data_dir>/node.key`, preferring the OS secret envelope when
    /// provided and falling back to owner-only `0600` plaintext otherwise.
    ///
    /// If a legacy `0600` plaintext keyfile exists and `envelope` is `Some`, it is migrated
    /// in place (atomically overwritten) to the wrapped format so no plaintext copy remains.
    pub fn load_or_generate_with_envelope(
        &self,
        envelope: Option<&dyn NodeKeyEnvelope>,
    ) -> Result<NodeIdentity, NodeError> {
        let parent = self
            .key_path
            .parent()
            .ok_or_else(|| NodeError::Keystore("keyfile has no parent directory".into()))?;
        ensure_secure_dir(parent)?;

        if self.key_path.exists() {
            return self.load_with_envelope(envelope);
        }

        let identity = NodeIdentity::generate()?;
        if let Some(env) = envelope {
            self.save_wrapped_atomic(&identity, env)?;
            eprintln!("ofo keystore: using os_native_v1 (new node key)");
        } else {
            self.save_atomic(&identity)?;
            eprintln!(
                "ofo keystore: using plaintext_0600 (new node key; OS secret store unavailable)"
            );
        }
        Ok(identity)
    }

    /// Loads and validates an existing keyfile without modifying disk state.
    pub fn load(&self) -> Result<NodeIdentity, NodeError> {
        self.load_with_envelope(None)
    }

    /// Loads an existing keyfile, unwrapping `OFOE` envelopes or migrating legacy `OFOK`
    /// plaintext files to `OFOE` when `envelope` is `Some`.
    pub fn load_with_envelope(
        &self,
        envelope: Option<&dyn NodeKeyEnvelope>,
    ) -> Result<NodeIdentity, NodeError> {
        check_file_mode_0600(&self.key_path)?;
        let raw = Zeroizing::new(fs::read(&self.key_path).map_err(|err| {
            NodeError::Keystore(format!(
                "failed to read keyfile {}: {err}",
                self.key_path.display()
            ))
        })?);

        if raw.len() < 5 {
            return Err(NodeError::Keystore("keyfile is truncated".into()));
        }

        let magic = &raw[..4];
        let version = raw[4];
        if version != KEYFILE_VERSION {
            return Err(NodeError::Keystore(format!(
                "unsupported keyfile version: {version}"
            )));
        }

        if magic == KEYFILE_WRAPPED_MAGIC {
            let env = envelope.ok_or_else(|| {
                NodeError::Keystore(
                    "node.key is wrapped with OS secret store, which is unavailable".into(),
                )
            })?;
            let plaintext = env
                .unwrap(&raw[5..])
                .map_err(|err| NodeError::Keystore(format!("failed to unwrap node.key: {err}")))?;
            let identity = parse_plaintext_payload(&plaintext)?;
            eprintln!("ofo keystore: using os_native_v1");
            return Ok(identity);
        }

        if magic != KEYFILE_MAGIC {
            return Err(NodeError::Keystore("invalid keyfile magic".into()));
        }

        let identity = parse_plaintext_payload(&raw)?;
        if let Some(env) = envelope {
            // Atomically replace plaintext 0600 with wrapped envelope; do not retain plaintext.
            self.save_wrapped_atomic(&identity, env)?;
            eprintln!("ofo keystore: migrated plaintext_0600 -> os_native_v1");
        } else {
            eprintln!("ofo keystore: using plaintext_0600 (OS secret store unavailable)");
        }
        Ok(identity)
    }

    fn save_wrapped_atomic(
        &self,
        identity: &NodeIdentity,
        envelope: &dyn NodeKeyEnvelope,
    ) -> Result<(), NodeError> {
        let mut plaintext = Zeroizing::new([0u8; KEYFILE_LEN]);
        plaintext[..4].copy_from_slice(KEYFILE_MAGIC);
        plaintext[4] = KEYFILE_VERSION;
        plaintext[5..37].copy_from_slice(identity.private_key());
        plaintext[37..69].copy_from_slice(identity.public_key());

        let ciphertext = envelope
            .wrap(&*plaintext)
            .map_err(|err| NodeError::Keystore(format!("failed to wrap node.key: {err}")))?;

        let mut wrapped = Vec::with_capacity(5 + ciphertext.len());
        wrapped.extend_from_slice(KEYFILE_WRAPPED_MAGIC);
        wrapped.push(KEYFILE_VERSION);
        wrapped.extend_from_slice(&ciphertext);

        self.write_bytes_atomic(&wrapped)
    }

    fn save_atomic(&self, identity: &NodeIdentity) -> Result<(), NodeError> {
        let mut payload = Zeroizing::new([0u8; KEYFILE_LEN]);
        payload[..4].copy_from_slice(KEYFILE_MAGIC);
        payload[4] = KEYFILE_VERSION;
        payload[5..37].copy_from_slice(identity.private_key());
        payload[37..69].copy_from_slice(identity.public_key());

        self.write_bytes_atomic(&*payload)
    }

    fn write_bytes_atomic(&self, bytes: &[u8]) -> Result<(), NodeError> {
        let parent = self
            .key_path
            .parent()
            .ok_or_else(|| NodeError::Keystore("keyfile has no parent directory".into()))?;

        let mut nonce = [0u8; 8];
        getrandom::getrandom(&mut nonce)
            .map_err(|err| NodeError::Keystore(format!("CSPRNG failed: {err}")))?;
        let suffix = u64::from_le_bytes(nonce);
        let tmp_path = parent.join(format!(".{KEYFILE_NAME}.tmp.{suffix:016x}"));

        let write_result = (|| -> Result<(), NodeError> {
            let mut tmp = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&tmp_path)?;
            tmp.write_all(bytes)?;
            tmp.sync_all()?;
            fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600))?;
            fs::rename(&tmp_path, &self.key_path)?;
            Ok(())
        })();

        if write_result.is_err() {
            let _ = fs::remove_file(&tmp_path);
        }
        write_result
    }
}

fn parse_plaintext_payload(buf: &[u8]) -> Result<NodeIdentity, NodeError> {
    if buf.len() != KEYFILE_LEN {
        return Err(NodeError::Keystore(format!(
            "keyfile has invalid length {} (expected {KEYFILE_LEN})",
            buf.len()
        )));
    }
    if &buf[..4] != KEYFILE_MAGIC {
        return Err(NodeError::Keystore("invalid keyfile magic".into()));
    }
    if buf[4] != KEYFILE_VERSION {
        return Err(NodeError::Keystore(format!(
            "unsupported keyfile version: {}",
            buf[4]
        )));
    }

    let mut priv_key = Zeroizing::new([0u8; 32]);
    priv_key.copy_from_slice(&buf[5..37]);
    let mut pub_key = [0u8; 32];
    pub_key.copy_from_slice(&buf[37..69]);

    NodeIdentity::from_keypair(priv_key, pub_key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn keystore_generates_0600_keyfile_and_reloads_identical_identity() {
        let dir = TempDir::new().unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let ks = Keystore::for_data_dir(dir.path());

        let id1 = ks.load_or_generate().unwrap();
        let mode = fs::metadata(ks.key_path()).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        let id2 = ks.load_or_generate().unwrap();
        assert_eq!(id1.node_id(), id2.node_id());
        assert_eq!(id1.public_key(), id2.public_key());
        assert_eq!(id1.display_id(), id2.display_id());
    }

    #[test]
    fn keystore_rejects_world_readable_keyfile() {
        let dir = TempDir::new().unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let ks = Keystore::for_data_dir(dir.path());
        ks.load_or_generate().unwrap();

        fs::set_permissions(ks.key_path(), fs::Permissions::from_mode(0o644)).unwrap();
        let err = ks.load().unwrap_err();
        assert!(matches!(
            err,
            NodeError::UnsafePermissions { mode: 0o644, .. }
        ));
    }

    #[test]
    fn keystore_rejects_corrupted_pubkey_mismatch() {
        let dir = TempDir::new().unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let ks = Keystore::for_data_dir(dir.path());
        ks.load_or_generate().unwrap();

        let mut bytes = fs::read(ks.key_path()).unwrap();
        bytes[68] ^= 0xFF;
        fs::write(ks.key_path(), &bytes).unwrap();
        fs::set_permissions(ks.key_path(), fs::Permissions::from_mode(0o600)).unwrap();

        let err = ks.load().unwrap_err();
        assert!(matches!(err, NodeError::Keystore(_)));
    }

    struct XorEnvelope;

    impl NodeKeyEnvelope for XorEnvelope {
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
    fn keystore_migrates_plaintext_0600_to_wrapped_envelope_in_place() {
        let dir = TempDir::new().unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let ks = Keystore::for_data_dir(dir.path());

        let id_plain = ks.load_or_generate().unwrap();
        assert_eq!(&fs::read(ks.key_path()).unwrap()[..4], KEYFILE_MAGIC);

        let env = XorEnvelope;
        let id_migrated = ks.load_or_generate_with_envelope(Some(&env)).unwrap();
        assert_eq!(id_plain.node_id(), id_migrated.node_id());

        let raw_after = fs::read(ks.key_path()).unwrap();
        assert_eq!(&raw_after[..4], KEYFILE_WRAPPED_MAGIC);
        assert_ne!(raw_after, id_plain.private_key());

        let err = ks.load_with_envelope(None).unwrap_err();
        assert!(matches!(err, NodeError::Keystore(_)));
    }
}
