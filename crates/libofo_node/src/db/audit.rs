//! `audit.db`: Append-only BLAKE3 hash-chained Action log with prune checkpoint anchor.
//!
//! The node opens it keyed: the checkpoint carries a MAC derived from the node key, so
//! rewriting `audit.db` alone is detected. It cannot detect someone who can also read
//! `node.key`, or who restores an older copy of the whole file.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ofo_proto::{AuditEntry, ProtoError, verify_audit_chain};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use crate::db::{blob_to_32, open_secure_sqlite};
use crate::error::NodeError;
use crate::identity::NodeKeyEnvelope;

const ANCHOR_PLAINTEXT_LEN: usize = 8 + 32;

/// Latest committed audit tip persisted outside `audit.db`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuditTipAnchorState {
    pub tip_seq: u64,
    pub tip_hash: [u8; 32],
}

/// Distinguishes a genuinely missing anchor from a corrupt payload or temporarily
/// locked/unavailable keyring.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnchorLoad {
    Found(AuditTipAnchorState),
    NotFound,
    Corrupt(String),
    Unavailable(String),
}

/// External rollback-detection anchor store for `audit.db`.
pub trait AuditTipAnchor: Send + Sync {
    fn load(&self) -> AnchorLoad;
    fn store(&self, state: &AuditTipAnchorState) -> Result<(), NodeError>;
    /// Returns `true` only once a persistent store outside `<data_dir>` has been reached
    /// successfully.
    fn is_persistent(&self) -> bool {
        true
    }
}

/// Atomic `0600` file-backed [`AuditTipAnchor`] encrypted with a [`NodeKeyEnvelope`].
///
/// Used on mobile platforms (Android/iOS) where the host provides a `NodeKeyEnvelope`.
/// **Not used on desktop** (Linux, macOS, Windows use the OS keyring directly).
///
/// **Security limitation:** stores ciphertext in `<data_dir>/audit.tip`. It detects
/// restoring `audit.db` alone, but does **not** detect paired rollback of `audit.db` and
/// `audit.tip` together.
pub struct EnvelopeAuditTipAnchor {
    path: PathBuf,
    envelope: Arc<dyn NodeKeyEnvelope>,
}

impl EnvelopeAuditTipAnchor {
    pub fn new(path: PathBuf, envelope: Arc<dyn NodeKeyEnvelope>) -> Self {
        Self { path, envelope }
    }
}

fn write_file_atomic_0600(path: &Path, bytes: &[u8]) -> Result<(), NodeError> {
    use std::io::Write;

    let tmp = path.with_extension("tmp");
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        crate::identity::ensure_secure_dir(parent)?;
    }
    {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    #[cfg(unix)]
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        let dir = std::fs::File::open(parent)?;
        dir.sync_all()?;
    }
    Ok(())
}

impl AuditTipAnchor for EnvelopeAuditTipAnchor {
    fn load(&self) -> AnchorLoad {
        let bytes = match std::fs::read(&self.path) {
            Ok(b) => b,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return AnchorLoad::NotFound,
            Err(err) => {
                return AnchorLoad::Unavailable(format!("failed to read audit tip anchor: {err}"));
            }
        };
        let plain = match self.envelope.unwrap(&bytes) {
            Ok(p) => p,
            Err(err) => {
                if err.starts_with("corrupt:") {
                    return AnchorLoad::Corrupt(format!(
                        "audit tip anchor failed integrity check: {err}"
                    ));
                }
                return AnchorLoad::Unavailable(format!(
                    "failed to unwrap audit tip anchor (OS keyring locked or unavailable): {err}"
                ));
            }
        };
        if plain.len() != ANCHOR_PLAINTEXT_LEN {
            return AnchorLoad::Corrupt(format!(
                "audit tip anchor payload has invalid length {} (expected {ANCHOR_PLAINTEXT_LEN})",
                plain.len()
            ));
        }
        let mut seq_bytes = [0u8; 8];
        seq_bytes.copy_from_slice(&plain[..8]);
        let mut hash = [0u8; 32];
        hash.copy_from_slice(&plain[8..40]);
        AnchorLoad::Found(AuditTipAnchorState {
            tip_seq: u64::from_be_bytes(seq_bytes),
            tip_hash: hash,
        })
    }

    fn store(&self, state: &AuditTipAnchorState) -> Result<(), NodeError> {
        let mut plain = zeroize::Zeroizing::new([0u8; ANCHOR_PLAINTEXT_LEN]);
        plain[..8].copy_from_slice(&state.tip_seq.to_be_bytes());
        plain[8..40].copy_from_slice(&state.tip_hash);
        let wrapped = self.envelope.wrap(&*plain).map_err(|e| {
            NodeError::AuditAnchorUnavailable(format!("failed to wrap audit tip anchor: {e}"))
        })?;
        write_file_atomic_0600(&self.path, &wrapped)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredAuditEntry {
    pub seq: u64,
    pub prev_hash: [u8; 32],
    pub actor_node_id: [u8; 32],
    pub capability: String,
    pub status_code: u32,
    pub payload_digest: [u8; 32],
    pub entry_hash: [u8; 32],
    pub recorded_at_boottime_ms: u64,
    pub recorded_at_unix_ms: u64,
    pub actor_mode: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditIntegrityReport {
    pub anchor_seq: u64,
    pub entry_count: usize,
    pub tip_seq: Option<u64>,
    pub tip_hash: [u8; 32],
}

struct RawRow {
    seq: u64,
    prev_hash: [u8; 32],
    actor_node_id: [u8; 32],
    capability: String,
    status_code: u32,
    payload_digest: [u8; 32],
    entry_hash: [u8; 32],
    recorded_at_boottime_ms: u64,
    recorded_at_unix_ms: u64,
    actor_mode: String,
}

/// Restricted-mode health state of `audit.db`.
///
/// The two failure causes stay strictly distinct:
/// - [`Self::Unavailable`]: keyring locked or storage inaccessible; clears when a retry succeeds.
/// - [`Self::Failed`]: tampering, rollback, or corrupt anchor detected; requires fresh local
///   authentication and chain rotation (`rotate_after_failure`) to preserve evidence and resume.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuditHealthState {
    Ok,
    Unavailable(String),
    Failed(String),
}

impl AuditHealthState {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Unavailable(_) => "unavailable",
            Self::Failed(_) => "failed",
        }
    }

    pub const fn is_restricted(&self) -> bool {
        !matches!(self, Self::Ok)
    }

    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::Ok => None,
            Self::Unavailable(msg) | Self::Failed(msg) => Some(msg.as_str()),
        }
    }
}

/// Append-only hash-chained SQLite audit store (`audit.db`).
pub struct AuditDb {
    path: PathBuf,
    conn: Mutex<Connection>,
    /// MAC key for the checkpoint. `None` only for unkeyed (test/tool) opens.
    key: Option<zeroize::Zeroizing<[u8; 32]>>,
    /// External rollback-detection tip anchor (stored outside `audit.db`).
    anchor: Option<Arc<dyn AuditTipAnchor>>,
    /// Current restricted-mode health state (`Ok`, `Unavailable`, or `Failed`).
    health: Mutex<AuditHealthState>,
    /// Most recent post-commit `anchor.store` failure (the entry IS committed in `audit.db`).
    anchor_sync_error: Mutex<Option<String>>,
}

impl std::fmt::Debug for AuditDb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuditDb").finish_non_exhaustive()
    }
}

impl AuditDb {
    /// Opens (and initializes if needed) `<path>` (`audit.db`).
    pub fn open(path: &Path) -> Result<Self, NodeError> {
        Self::open_inner(path, None, None)
    }

    /// Opens `audit.db` with the checkpoint authenticated by `key`, so editing the file
    /// without also reading the key is detected.
    pub fn open_keyed(path: &Path, key: [u8; 32]) -> Result<Self, NodeError> {
        Self::open_inner(path, Some(zeroize::Zeroizing::new(key)), None)
    }

    /// Opens `audit.db` with both checkpoint MAC `key` and an external rollback `anchor`.
    pub fn open_keyed_with_anchor(
        path: &Path,
        key: [u8; 32],
        anchor: Arc<dyn AuditTipAnchor>,
    ) -> Result<Self, NodeError> {
        Self::open_inner(path, Some(zeroize::Zeroizing::new(key)), Some(anchor))
    }

    fn open_inner(
        path: &Path,
        key: Option<zeroize::Zeroizing<[u8; 32]>>,
        anchor: Option<Arc<dyn AuditTipAnchor>>,
    ) -> Result<Self, NodeError> {
        let conn = open_secure_sqlite(path)?;
        let genesis = [0u8; 32];
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS audit_checkpoint (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                anchor_seq INTEGER NOT NULL,
                anchor_prev_hash BLOB NOT NULL,
                tip_seq INTEGER,
                tip_hash BLOB NOT NULL,
                pruned_at_boottime_ms INTEGER
            );
            CREATE TABLE IF NOT EXISTS audit_log (
                seq INTEGER PRIMARY KEY,
                prev_hash BLOB NOT NULL,
                actor_node_id BLOB NOT NULL,
                capability TEXT NOT NULL,
                status_code INTEGER NOT NULL,
                payload_digest BLOB NOT NULL,
                entry_hash BLOB NOT NULL,
                recorded_at_boottime_ms INTEGER NOT NULL,
                recorded_at_unix_ms INTEGER NOT NULL DEFAULT 0,
                actor_mode TEXT NOT NULL DEFAULT ''
            );",
        )?;
        // Safe migrations for existing audit.db files.
        let _ = conn.execute(
            "ALTER TABLE audit_log ADD COLUMN recorded_at_unix_ms INTEGER NOT NULL DEFAULT 0",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE audit_log ADD COLUMN actor_mode TEXT NOT NULL DEFAULT ''",
            [],
        );
        conn.execute(
            "INSERT OR IGNORE INTO audit_checkpoint
                (id, anchor_seq, anchor_prev_hash, tip_seq, tip_hash, pruned_at_boottime_ms)
             VALUES (1, 0, ?1, NULL, ?1, NULL)",
            params![genesis.as_slice()],
        )?;
        let has_mac: i64 = conn.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('audit_checkpoint') WHERE name = 'mac'",
            [],
            |row| row.get(0),
        )?;
        if has_mac == 0 {
            conn.execute_batch("ALTER TABLE audit_checkpoint ADD COLUMN mac BLOB")?;
        }
        if let Some(key) = &key {
            // Only a brand-new, empty log may be signed without an existing MAC.
            let fresh: bool = conn.query_row(
                "SELECT mac IS NULL AND tip_seq IS NULL AND anchor_seq = 0
                        AND NOT EXISTS (SELECT 1 FROM audit_log)
                 FROM audit_checkpoint WHERE id = 1",
                [],
                |row| row.get(0),
            )?;
            if fresh {
                sign_checkpoint(&conn, key)?;
            }
        }
        Ok(Self {
            path: path.to_path_buf(),
            conn: Mutex::new(conn),
            key,
            anchor,
            health: Mutex::new(AuditHealthState::Ok),
            anchor_sync_error: Mutex::new(None),
        })
    }

    /// Appends an entry to the hash-chained audit log and returns `(seq, entry_hash)`.
    pub fn append(
        &self,
        actor_node_id: [u8; 32],
        capability: &str,
        status_code: u32,
        payload_digest: [u8; 32],
        recorded_at_boottime_ms: u64,
    ) -> Result<(u64, [u8; 32]), NodeError> {
        self.append_with_mode(
            actor_node_id,
            "",
            capability,
            status_code,
            payload_digest,
            recorded_at_boottime_ms,
        )
    }

    /// Same as [`Self::append`], recording an explicit `actor_mode` (`"controller"` / `"target"`).
    pub fn append_with_mode(
        &self,
        actor_node_id: [u8; 32],
        actor_mode: &str,
        capability: &str,
        status_code: u32,
        payload_digest: [u8; 32],
        recorded_at_boottime_ms: u64,
    ) -> Result<(u64, [u8; 32]), NodeError> {
        let recorded_at_unix_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
            .unwrap_or(0);
        let mut conn = self.conn.lock().expect("audit.db mutex poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let (anchor_seq, anchor_prev_blob): (i64, Vec<u8>) = tx.query_row(
            "SELECT anchor_seq, anchor_prev_hash FROM audit_checkpoint WHERE id = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let anchor_seq_u64 = u64::try_from(anchor_seq).unwrap_or(0);
        let anchor_prev = blob_to_32(&anchor_prev_blob, "audit_checkpoint.anchor_prev_hash")?;

        let last: Option<(i64, Vec<u8>)> = tx
            .query_row(
                "SELECT seq, entry_hash FROM audit_log ORDER BY seq DESC LIMIT 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;

        let (seq, prev_hash) = match last {
            Some((last_seq, last_hash_blob)) => (
                u64::try_from(last_seq).unwrap_or(0).saturating_add(1),
                blob_to_32(&last_hash_blob, "audit_log.entry_hash")?,
            ),
            None => (anchor_seq_u64, anchor_prev),
        };

        // Never extend (and so re-sign) a log that was edited behind our back.
        if let Some(key) = &self.key {
            if let Err(err) = check_checkpoint_mac(&tx, key) {
                self.latch_failed(err.to_string());
                return Err(err);
            }
            let tip: Vec<u8> = tx.query_row(
                "SELECT tip_hash FROM audit_checkpoint WHERE id = 1",
                [],
                |row| row.get(0),
            )?;
            if tip.as_slice() != prev_hash.as_slice() {
                let err = NodeError::Proto(ProtoError::AuditChainMismatch { seq });
                self.latch_failed(err.to_string());
                return Err(err);
            }
        }

        let entry = AuditEntry {
            seq,
            prev_hash,
            actor_node_id,
            capability,
            status_code,
            payload_digest,
        };
        let entry_hash = entry.chain_hash();

        tx.execute(
            "INSERT INTO audit_log (
                seq, prev_hash, actor_node_id, capability,
                status_code, payload_digest, entry_hash, recorded_at_boottime_ms,
                recorded_at_unix_ms, actor_mode
             )
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                i64::try_from(seq).map_err(|_| NodeError::InvalidArgument(
                    "audit seq overflowed i64::MAX".into()
                ))?,
                prev_hash.as_slice(),
                actor_node_id.as_slice(),
                capability,
                i64::from(status_code),
                payload_digest.as_slice(),
                entry_hash.as_slice(),
                i64::try_from(recorded_at_boottime_ms).unwrap_or(i64::MAX),
                i64::try_from(recorded_at_unix_ms).unwrap_or(i64::MAX),
                actor_mode,
            ],
        )?;

        tx.execute(
            "UPDATE audit_checkpoint SET tip_seq = ?1, tip_hash = ?2 WHERE id = 1",
            params![
                i64::try_from(seq).unwrap_or(i64::MAX),
                entry_hash.as_slice()
            ],
        )?;
        if let Some(key) = &self.key {
            sign_checkpoint(&tx, key)?;
        }

        tx.commit()?;
        // Mutex `conn` stays held across commit + anchor write so concurrent commits
        // cannot overwrite a newer tip with an older one.
        // The row IS already committed in `audit.db`: if `anchor.store` fails, record the
        // sync error and log it, but return `Ok` so callers do not treat the Action as
        // unrecorded or execute it again.
        if let Some(anchor) = &self.anchor {
            // Freeze the external anchor while `Failed`.
            // While `Unavailable`, load and verify the chain still contains the anchor's
            // `(tip_seq, tip_hash)` before advancing it — never blindly overwrite!
            let current_health = self
                .health
                .lock()
                .expect("audit health mutex poisoned")
                .clone();
            let may_store = match current_health {
                AuditHealthState::Failed(_) => {
                    eprintln!(
                        "ofo audit warning: anchor frozen while Failed; entry seq {seq} recorded without advancing anchor."
                    );
                    false
                }
                AuditHealthState::Unavailable(_) => match anchor.load() {
                    AnchorLoad::Found(tip) => {
                        let stored_blob: Option<Vec<u8>> = conn
                            .query_row(
                                "SELECT entry_hash FROM audit_log WHERE seq = ?1",
                                params![i64::try_from(tip.tip_seq).unwrap_or(i64::MAX)],
                                |row| row.get(0),
                            )
                            .optional()?;
                        let matches_anchor = stored_blob
                            .as_deref()
                            .and_then(|b| <[u8; 32]>::try_from(b).ok())
                            .is_some_and(|h| seq >= tip.tip_seq && h == tip.tip_hash);
                        if matches_anchor {
                            true
                        } else {
                            let msg = format!(
                                "Audit log rollback or fork detected before updating anchor at seq {}.",
                                tip.tip_seq
                            );
                            eprintln!("ofo audit integrity failure: {msg}");
                            self.latch_failed(msg);
                            false
                        }
                    }
                    AnchorLoad::Corrupt(reason) => {
                        eprintln!("ofo audit integrity failure: {reason}");
                        self.latch_failed(reason);
                        false
                    }
                    AnchorLoad::Unavailable(reason) => {
                        eprintln!(
                            "ofo audit warning: anchor unavailable during append seq {seq}; entry committed without updating anchor: {reason}"
                        );
                        false
                    }
                    AnchorLoad::NotFound => {
                        if anchor.is_persistent() {
                            let msg =
                                "Audit tip anchor is missing while audit.db contains entries."
                                    .to_owned();
                            eprintln!("ofo audit integrity failure: {msg}");
                            self.latch_failed(msg);
                        }
                        false
                    }
                },
                AuditHealthState::Ok => true,
            };

            if may_store {
                if let Err(err) = anchor.store(&AuditTipAnchorState {
                    tip_seq: seq,
                    tip_hash: entry_hash,
                }) {
                    let msg = format!(
                        "entry seq {seq} is committed in audit.db, but anchor persist failed: {err}"
                    );
                    eprintln!("ofo audit anchor error: {msg}");
                    *self
                        .anchor_sync_error
                        .lock()
                        .expect("anchor_sync_error mutex poisoned") = Some(msg.clone());
                    // Refuse new Actions until a retry re-syncs the anchor; the finished
                    // Action IS committed, so still return Ok below.
                    self.latch_unavailable(msg);
                } else {
                    *self
                        .anchor_sync_error
                        .lock()
                        .expect("anchor_sync_error mutex poisoned") = None;
                }
            }
        }
        Ok((seq, entry_hash))
    }

    /// Returns the current audit health state (`Ok`, `Unavailable`, or `Failed`).
    /// While restricted (`Unavailable` or `Failed`), new remote and self Commands, pairing,
    /// and grant changes are refused; local Halt, remote Kill, `cancel`, revocation, status,
    /// audit view/export, and the Controller role on a dual node continue to work.
    pub fn health(&self) -> AuditHealthState {
        self.health
            .lock()
            .expect("audit health mutex poisoned")
            .clone()
    }

    /// Returns `true` when the audit log is currently `Unavailable` or `Failed`.
    pub fn is_restricted(&self) -> bool {
        self.health().is_restricted()
    }

    /// Returns the failure reason when restricted (`Unavailable` or `Failed`), if any.
    pub fn integrity_failure(&self) -> Option<String> {
        self.health().reason().map(str::to_owned)
    }

    /// Returns `true` when rollback protection is backed by a persistent anchor outside
    /// `audit.db`. Returns `false` when no anchor is configured or when the backend is
    /// volatile (e.g. Linux `keyutils` session keyring without Secret Service).
    pub fn rollback_protection_available(&self) -> bool {
        self.anchor.as_ref().is_some_and(|a| a.is_persistent())
    }

    /// Returns the most recent post-commit `anchor.store` failure, if any.
    pub fn anchor_sync_error(&self) -> Option<String> {
        self.anchor_sync_error
            .lock()
            .expect("anchor_sync_error mutex poisoned")
            .clone()
    }

    fn latch_failed(&self, reason: String) {
        *self.health.lock().expect("audit health mutex poisoned") =
            AuditHealthState::Failed(reason);
    }

    fn latch_unavailable(&self, reason: String) {
        let mut h = self.health.lock().expect("audit health mutex poisoned");
        // Never downgrade a detected integrity failure to Unavailable.
        if !matches!(*h, AuditHealthState::Failed(_)) {
            *h = AuditHealthState::Unavailable(reason);
        }
    }

    fn latch_for_error(&self, err: &NodeError) {
        match err {
            NodeError::AuditAnchorUnavailable(_) | NodeError::Io(_) | NodeError::Sqlite(_) => {
                self.latch_unavailable(err.to_string());
            }
            _ => self.latch_failed(err.to_string()),
        }
    }

    /// Preserves the failed `audit.db` as `audit.failed.<unix_ms>.db` (never deletes evidence),
    /// starts a fresh signed hash chain, updates the external anchor, and records an
    /// `audit.chain_rotated` entry noting that the previous chain failed and who acknowledged it.
    ///
    /// Callers MUST verify fresh local authentication before invoking this method.
    pub fn rotate_after_failure(
        &self,
        acknowledged_by: [u8; 32],
        now_boottime_ms: u64,
    ) -> Result<PathBuf, NodeError> {
        let prior_reason = match self.health() {
            AuditHealthState::Failed(msg) => msg,
            AuditHealthState::Unavailable(msg) => {
                return Err(NodeError::AuditAnchorUnavailable(format!(
                    "audit log is unavailable (not failed); retry verification instead: {msg}"
                )));
            }
            AuditHealthState::Ok => {
                return Err(NodeError::InvalidArgument(
                    "audit log is healthy; rotation after failure is not needed".into(),
                ));
            }
        };

        let mut conn = self.conn.lock().expect("audit.db mutex poisoned");
        let unix_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
            .unwrap_or(0);
        let mut archive_path = self
            .path
            .with_file_name(format!("audit.failed.{unix_ms}.db"));
        let mut suffix_idx = 1u64;
        while archive_path.exists() {
            archive_path = self
                .path
                .with_file_name(format!("audit.failed.{unix_ms}-{suffix_idx}.db"));
            suffix_idx = suffix_idx.saturating_add(1);
        }

        // Replace live connection with a temporary in-memory handle before renaming the file.
        let placeholder = Connection::open_in_memory()?;
        drop(std::mem::replace(&mut *conn, placeholder));

        std::fs::rename(&self.path, &archive_path)?;
        // Preserve WAL/SHM sidecars if present so no evidence is lost.
        for suffix in ["-wal", "-shm"] {
            let sidecar = PathBuf::from(format!("{}{}", self.path.display(), suffix));
            if sidecar.exists() {
                let archive_sidecar =
                    PathBuf::from(format!("{}{}", archive_path.display(), suffix));
                let _ = std::fs::rename(&sidecar, &archive_sidecar);
            }
        }
        #[cfg(unix)]
        if let Some(parent) = self.path.parent()
            && !parent.as_os_str().is_empty()
        {
            let dir = std::fs::File::open(parent)?;
            dir.sync_all()?;
        }

        let fresh = Self::open_inner(&self.path, self.key.clone(), self.anchor.clone())?;
        *conn = fresh
            .conn
            .into_inner()
            .expect("fresh audit.db mutex poisoned");

        let digest_input = format!("{}:{prior_reason}", archive_path.display());
        let digest = *blake3::hash(digest_input.as_bytes()).as_bytes();
        let genesis = [0u8; 32];
        let entry = AuditEntry {
            seq: 0,
            prev_hash: genesis,
            actor_node_id: acknowledged_by,
            capability: "audit.chain_rotated",
            status_code: 0,
            payload_digest: digest,
        };
        let entry_hash = entry.chain_hash();

        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO audit_log (
                seq, prev_hash, actor_node_id, capability,
                status_code, payload_digest, entry_hash, recorded_at_boottime_ms,
                recorded_at_unix_ms, actor_mode
             ) VALUES (0, ?1, ?2, 'audit.chain_rotated', 0, ?3, ?4, ?5, ?6, 'owner')",
            params![
                genesis.as_slice(),
                acknowledged_by.as_slice(),
                digest.as_slice(),
                entry_hash.as_slice(),
                i64::try_from(now_boottime_ms).unwrap_or(i64::MAX),
                i64::try_from(unix_ms).unwrap_or(i64::MAX),
            ],
        )?;
        tx.execute(
            "UPDATE audit_checkpoint SET tip_seq = 0, tip_hash = ?1 WHERE id = 1",
            params![entry_hash.as_slice()],
        )?;
        if let Some(key) = &self.key {
            sign_checkpoint(&tx, key)?;
        }
        tx.commit()?;

        if let Some(anchor) = &self.anchor {
            anchor.store(&AuditTipAnchorState {
                tip_seq: 0,
                tip_hash: entry_hash,
            })?;
        }
        *self
            .anchor_sync_error
            .lock()
            .expect("anchor_sync_error mutex poisoned") = None;
        *self.health.lock().expect("audit health mutex poisoned") = AuditHealthState::Ok;
        eprintln!(
            "ofo audit recovery: previous failed chain preserved at {}; new chain started.",
            archive_path.display()
        );
        Ok(archive_path)
    }

    /// Verifies the entire stored audit log against `audit_checkpoint` and the external
    /// rollback anchor (when configured).
    ///
    /// If verification succeeds, clears [`AuditHealthState::Unavailable`] back to `Ok`.
    /// Never auto-clears [`AuditHealthState::Failed`]; use [`Self::rotate_after_failure`].
    pub fn verify_integrity(&self) -> Result<AuditIntegrityReport, NodeError> {
        let conn = self.conn.lock().expect("audit.db mutex poisoned");
        if let Some(key) = &self.key
            && let Err(err) = check_checkpoint_mac(&conn, key)
        {
            self.latch_for_error(&err);
            return Err(err);
        }
        let report = match verify_integrity_conn(&conn) {
            Ok(r) => r,
            Err(err) => {
                self.latch_for_error(&err);
                return Err(err);
            }
        };
        if let Some(anchor) = &self.anchor
            && let Err(err) = verify_external_anchor(&conn, anchor.as_ref(), &report)
        {
            self.latch_for_error(&err);
            return Err(err);
        }
        let mut h = self.health.lock().expect("audit health mutex poisoned");
        if matches!(*h, AuditHealthState::Unavailable(_)) {
            *h = AuditHealthState::Ok;
        }
        *self
            .anchor_sync_error
            .lock()
            .expect("anchor_sync_error mutex poisoned") = None;
        Ok(report)
    }

    /// Prunes entries `<= up_to_seq` after verifying chain integrity, advancing the checkpoint anchor.
    pub fn prune_through(&self, up_to_seq: u64, now_boottime_ms: u64) -> Result<usize, NodeError> {
        let mut conn = self.conn.lock().expect("audit.db mutex poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(key) = &self.key {
            check_checkpoint_mac(&tx, key)?;
        }
        let report = verify_integrity_conn(&tx)?;

        if up_to_seq < report.anchor_seq {
            return Ok(0);
        }

        let target_hash_blob: Option<Vec<u8>> = tx
            .query_row(
                "SELECT entry_hash FROM audit_log WHERE seq = ?1",
                params![i64::try_from(up_to_seq).unwrap_or(i64::MAX)],
                |row| row.get(0),
            )
            .optional()?;
        let Some(target_hash_blob) = target_hash_blob else {
            return Err(NodeError::InvalidArgument(format!(
                "cannot prune through non-existent audit seq {up_to_seq}"
            )));
        };
        let target_hash = blob_to_32(&target_hash_blob, "audit_log.entry_hash")?;
        let new_anchor_seq = up_to_seq.saturating_add(1);

        let deleted = tx.execute(
            "DELETE FROM audit_log WHERE seq <= ?1",
            params![i64::try_from(up_to_seq).unwrap_or(i64::MAX)],
        )?;
        tx.execute(
            "UPDATE audit_checkpoint
             SET anchor_seq = ?1, anchor_prev_hash = ?2, pruned_at_boottime_ms = ?3
             WHERE id = 1",
            params![
                i64::try_from(new_anchor_seq).unwrap_or(i64::MAX),
                target_hash.as_slice(),
                i64::try_from(now_boottime_ms).unwrap_or(i64::MAX),
            ],
        )?;
        if let Some(key) = &self.key {
            sign_checkpoint(&tx, key)?;
        }
        tx.commit()?;
        Ok(deleted)
    }

    /// Lists stored audit entries in ascending sequence order.
    pub fn list_entries(
        &self,
        limit: usize,
        from_seq: Option<u64>,
    ) -> Result<Vec<StoredAuditEntry>, NodeError> {
        let conn = self.conn.lock().expect("audit.db mutex poisoned");
        let start = i64::try_from(from_seq.unwrap_or(0)).unwrap_or(0);
        let lim = i64::try_from(limit).unwrap_or(i64::MAX);
        let mut stmt = conn.prepare(
            "SELECT seq, prev_hash, actor_node_id, capability, status_code,
                    payload_digest, entry_hash, recorded_at_boottime_ms,
                    recorded_at_unix_ms, actor_mode
             FROM audit_log
             WHERE seq >= ?1
             ORDER BY seq ASC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![start, lim], parse_raw_row)?;
        let mut out = Vec::new();
        for item in rows {
            let r = item??;
            out.push(StoredAuditEntry {
                seq: r.seq,
                prev_hash: r.prev_hash,
                actor_node_id: r.actor_node_id,
                capability: r.capability,
                status_code: r.status_code,
                payload_digest: r.payload_digest,
                entry_hash: r.entry_hash,
                recorded_at_boottime_ms: r.recorded_at_boottime_ms,
                recorded_at_unix_ms: r.recorded_at_unix_ms,
                actor_mode: r.actor_mode,
            });
        }
        Ok(out)
    }
}

fn checkpoint_mac(conn: &Connection, key: &[u8; 32]) -> Result<blake3::Hash, NodeError> {
    let (anchor_seq, anchor_prev, tip_seq, tip_hash): (i64, Vec<u8>, Option<i64>, Vec<u8>) = conn
        .query_row(
        "SELECT anchor_seq, anchor_prev_hash, tip_seq, tip_hash
             FROM audit_checkpoint WHERE id = 1",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )?;
    let mut h = blake3::Hasher::new_keyed(key);
    h.update(&anchor_seq.to_be_bytes());
    h.update(&blob_to_32(
        &anchor_prev,
        "audit_checkpoint.anchor_prev_hash",
    )?);
    h.update(&tip_seq.unwrap_or(-1).to_be_bytes());
    h.update(&blob_to_32(&tip_hash, "audit_checkpoint.tip_hash")?);
    Ok(h.finalize())
}

fn sign_checkpoint(conn: &Connection, key: &[u8; 32]) -> Result<(), NodeError> {
    let mac = checkpoint_mac(conn, key)?;
    conn.execute(
        "UPDATE audit_checkpoint SET mac = ?1 WHERE id = 1",
        params![mac.as_bytes().as_slice()],
    )?;
    Ok(())
}

fn check_checkpoint_mac(conn: &Connection, key: &[u8; 32]) -> Result<(), NodeError> {
    let stored: Option<Vec<u8>> =
        conn.query_row("SELECT mac FROM audit_checkpoint WHERE id = 1", [], |row| {
            row.get(0)
        })?;
    let expected = checkpoint_mac(conn, key)?;
    // `blake3::Hash` equality is constant-time.
    let ok = stored
        .and_then(|b| <[u8; 32]>::try_from(b).ok())
        .is_some_and(|b| blake3::Hash::from(b) == expected);
    if ok {
        Ok(())
    } else {
        Err(NodeError::Keystore(
            "audit.db checkpoint failed authentication".into(),
        ))
    }
}

fn parse_raw_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Result<RawRow, NodeError>> {
    let seq: i64 = row.get(0)?;
    let prev_hash: Vec<u8> = row.get(1)?;
    let actor_node_id: Vec<u8> = row.get(2)?;
    let capability: String = row.get(3)?;
    let status_code: i64 = row.get(4)?;
    let payload_digest: Vec<u8> = row.get(5)?;
    let entry_hash: Vec<u8> = row.get(6)?;
    let recorded_at: i64 = row.get(7)?;
    let recorded_at_unix_ms: i64 = row.get(8)?;
    let actor_mode: String = row.get(9)?;

    Ok((|| -> Result<RawRow, NodeError> {
        Ok(RawRow {
            seq: u64::try_from(seq)
                .map_err(|_| NodeError::InvalidArgument("negative audit seq".into()))?,
            prev_hash: blob_to_32(&prev_hash, "audit_log.prev_hash")?,
            actor_node_id: blob_to_32(&actor_node_id, "audit_log.actor_node_id")?,
            capability,
            status_code: u32::try_from(status_code)
                .map_err(|_| NodeError::InvalidArgument("invalid audit status_code".into()))?,
            payload_digest: blob_to_32(&payload_digest, "audit_log.payload_digest")?,
            entry_hash: blob_to_32(&entry_hash, "audit_log.entry_hash")?,
            recorded_at_boottime_ms: u64::try_from(recorded_at).unwrap_or(0),
            recorded_at_unix_ms: u64::try_from(recorded_at_unix_ms).unwrap_or(0),
            actor_mode,
        })
    })())
}

fn verify_integrity_conn(conn: &Connection) -> Result<AuditIntegrityReport, NodeError> {
    let (anchor_seq_i64, anchor_prev_blob, tip_seq_opt, tip_hash_blob): (
        i64,
        Vec<u8>,
        Option<i64>,
        Vec<u8>,
    ) = conn.query_row(
        "SELECT anchor_seq, anchor_prev_hash, tip_seq, tip_hash FROM audit_checkpoint WHERE id = 1",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )?;

    let anchor_seq = u64::try_from(anchor_seq_i64).unwrap_or(0);
    let anchor_prev = blob_to_32(&anchor_prev_blob, "audit_checkpoint.anchor_prev_hash")?;
    let expected_tip_seq = tip_seq_opt.and_then(|v| u64::try_from(v).ok());
    let expected_tip_hash = blob_to_32(&tip_hash_blob, "audit_checkpoint.tip_hash")?;

    let mut stmt = conn.prepare(
        "SELECT seq, prev_hash, actor_node_id, capability, status_code,
                payload_digest, entry_hash, recorded_at_boottime_ms,
                recorded_at_unix_ms, actor_mode
         FROM audit_log
         ORDER BY seq ASC",
    )?;
    let mapped = stmt.query_map([], parse_raw_row)?;
    let mut raw_rows = Vec::new();
    for item in mapped {
        raw_rows.push(item??);
    }

    // Detect gaps/deletions/insertions against contiguous sequence numbers from anchor_seq.
    for (idx, row) in raw_rows.iter().enumerate() {
        let expected_seq = anchor_seq.saturating_add(idx as u64);
        if row.seq != expected_seq {
            return Err(NodeError::Proto(ProtoError::AuditChainMismatch {
                seq: expected_seq,
            }));
        }
    }

    let chain_pairs: Vec<(AuditEntry<'_>, [u8; 32])> = raw_rows
        .iter()
        .map(|r| {
            (
                AuditEntry {
                    seq: r.seq,
                    prev_hash: r.prev_hash,
                    actor_node_id: r.actor_node_id,
                    capability: r.capability.as_str(),
                    status_code: r.status_code,
                    payload_digest: r.payload_digest,
                },
                r.entry_hash,
            )
        })
        .collect();

    let computed_tip = verify_audit_chain(&chain_pairs, anchor_prev)?;

    if let Some(tip_seq) = expected_tip_seq {
        if tip_seq >= anchor_seq {
            let actual_last_seq = raw_rows.last().map(|r| r.seq);
            if actual_last_seq != Some(tip_seq) || computed_tip != expected_tip_hash {
                return Err(NodeError::Proto(ProtoError::AuditChainMismatch {
                    seq: tip_seq,
                }));
            }
        } else if computed_tip != expected_tip_hash {
            return Err(NodeError::Proto(ProtoError::AuditChainMismatch {
                seq: anchor_seq,
            }));
        }
    }

    Ok(AuditIntegrityReport {
        anchor_seq,
        entry_count: raw_rows.len(),
        tip_seq: raw_rows.last().map(|r| r.seq).or(expected_tip_seq),
        tip_hash: computed_tip,
    })
}

fn verify_external_anchor(
    conn: &Connection,
    anchor: &dyn AuditTipAnchor,
    report: &AuditIntegrityReport,
) -> Result<(), NodeError> {
    match anchor.load() {
        AnchorLoad::Corrupt(reason) => {
            eprintln!("ofo audit integrity failure: {reason}");
            Err(NodeError::AuditIntegrity(reason))
        }
        AnchorLoad::Unavailable(reason) => {
            eprintln!("ofo audit anchor unavailable: {reason}");
            Err(NodeError::AuditAnchorUnavailable(reason))
        }
        AnchorLoad::NotFound => {
            if !anchor.is_persistent() {
                // Non-persistent keyring (e.g. Linux `keyutils` session keyring cleared on reboot).
                // Do not falsely claim rollback protection OR falsely report tampering.
                eprintln!(
                    "ofo audit warning: rollback protection unavailable (non-persistent keyring backend has no anchor after restart)."
                );
                return Ok(());
            }
            if report.tip_seq.is_some() {
                let msg = "Audit tip anchor is missing while audit.db contains entries.".to_owned();
                eprintln!("ofo audit integrity failure: {msg}");
                return Err(NodeError::AuditIntegrity(msg));
            }
            Ok(())
        }
        AnchorLoad::Found(tip) => {
            let Some(db_tip_seq) = report.tip_seq else {
                let msg = format!(
                    "Audit database is empty while external tip anchor exists at seq {}.",
                    tip.tip_seq
                );
                eprintln!("ofo audit integrity failure: {msg}");
                return Err(NodeError::AuditIntegrity(msg));
            };
            if db_tip_seq < tip.tip_seq {
                let msg = format!(
                    "Audit log rollback detected: database tip seq {db_tip_seq} is behind anchor seq {}.",
                    tip.tip_seq
                );
                eprintln!("ofo audit integrity failure: {msg}");
                return Err(NodeError::AuditIntegrity(msg));
            }
            let stored_hash_blob: Option<Vec<u8>> = conn
                .query_row(
                    "SELECT entry_hash FROM audit_log WHERE seq = ?1",
                    params![i64::try_from(tip.tip_seq).unwrap_or(i64::MAX)],
                    |row| row.get(0),
                )
                .optional()?;
            let Some(blob) = stored_hash_blob else {
                let msg = format!(
                    "Audit log missing anchored entry at seq {} (rewritten or pruned past anchor).",
                    tip.tip_seq
                );
                eprintln!("ofo audit integrity failure: {msg}");
                return Err(NodeError::AuditIntegrity(msg));
            };
            let db_hash_at_tip = blob_to_32(&blob, "audit_log.entry_hash")?;
            if db_hash_at_tip != tip.tip_hash {
                let msg = format!(
                    "Audit log fork or rewritten chain detected at seq {}.",
                    tip.tip_seq
                );
                eprintln!("ofo audit integrity failure: {msg}");
                return Err(NodeError::AuditIntegrity(msg));
            }
            if db_tip_seq > tip.tip_seq {
                eprintln!(
                    "ofo audit warning: database tip seq {db_tip_seq} is ahead of anchor seq {} with valid linked chain; advancing anchor.",
                    tip.tip_seq
                );
                anchor.store(&AuditTipAnchorState {
                    tip_seq: db_tip_seq,
                    tip_hash: report.tip_hash,
                })?;
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    use tempfile::TempDir;

    #[test]
    fn audit_db_prune_checkpoint_preserves_verification() {
        let dir = TempDir::new().unwrap();
        std::fs::set_permissions(
            dir.path(),
            std::os::unix::fs::PermissionsExt::from_mode(0o700),
        )
        .unwrap();
        let db = AuditDb::open(&dir.path().join("audit.db")).unwrap();
        let actor = [0xAA; 32];
        let digest = *blake3::hash(b"meta").as_bytes();

        for i in 0..5u64 {
            let (seq, _) = db
                .append(actor, "device.battery", 1, digest, 100 + i)
                .unwrap();
            assert_eq!(seq, i);
        }

        let report = db.verify_integrity().unwrap();
        assert_eq!(report.entry_count, 5);
        assert_eq!(report.anchor_seq, 0);
        assert_eq!(report.tip_seq, Some(4));

        // Prune rows 0..=2, anchoring at seq 3.
        let pruned = db.prune_through(2, 999).unwrap();
        assert_eq!(pruned, 3);

        let after_prune = db.verify_integrity().unwrap();
        assert_eq!(after_prune.anchor_seq, 3);
        assert_eq!(after_prune.entry_count, 2);
        assert_eq!(after_prune.tip_seq, Some(4));
        assert_eq!(after_prune.tip_hash, report.tip_hash);
    }

    struct MemAnchor {
        state: Mutex<AnchorLoad>,
        fail_store: Mutex<bool>,
    }

    impl MemAnchor {
        fn new(initial: AnchorLoad) -> Arc<Self> {
            Arc::new(Self {
                state: Mutex::new(initial),
                fail_store: Mutex::new(false),
            })
        }

        fn get(&self) -> AnchorLoad {
            self.state.lock().unwrap().clone()
        }
    }

    impl AuditTipAnchor for MemAnchor {
        fn load(&self) -> AnchorLoad {
            self.state.lock().unwrap().clone()
        }

        fn store(&self, state: &AuditTipAnchorState) -> Result<(), NodeError> {
            if *self.fail_store.lock().unwrap() {
                return Err(NodeError::AuditAnchorUnavailable(
                    "simulated anchor store failure".into(),
                ));
            }
            *self.state.lock().unwrap() = AnchorLoad::Found(*state);
            Ok(())
        }
    }

    struct XorTestEnvelope {
        corrupt_unwrap: bool,
    }

    impl NodeKeyEnvelope for XorTestEnvelope {
        fn wrap(&self, plaintext: &[u8]) -> Result<Vec<u8>, String> {
            Ok(plaintext.iter().map(|b| b ^ 0xA5).collect())
        }

        fn unwrap(&self, ciphertext: &[u8]) -> Result<zeroize::Zeroizing<Vec<u8>>, String> {
            if self.corrupt_unwrap {
                return Err("corrupt: authentication tag mismatch".into());
            }
            Ok(zeroize::Zeroizing::new(
                ciphertext.iter().map(|b| b ^ 0xA5).collect(),
            ))
        }
    }

    #[test]
    fn anchor_recovers_crash_ahead_with_matching_hash_and_advances() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let key = [0x11u8; 32];
        let anchor = MemAnchor::new(AnchorLoad::NotFound);
        let db = AuditDb::open_keyed_with_anchor(&dir.path().join("audit.db"), key, anchor.clone())
            .unwrap();

        let (s0, h0) = db.append([1u8; 32], "a", 0, [0u8; 32], 10).unwrap();
        let (s1, h1) = db.append([1u8; 32], "b", 0, [0u8; 32], 20).unwrap();

        // Simulate crash between commit of s1 and anchor update (anchor still at s0).
        *anchor.state.lock().unwrap() = AnchorLoad::Found(AuditTipAnchorState {
            tip_seq: s0,
            tip_hash: h0,
        });
        let report = db.verify_integrity().unwrap();
        assert_eq!(report.tip_seq, Some(s1));
        assert_eq!(
            anchor.get(),
            AnchorLoad::Found(AuditTipAnchorState {
                tip_seq: s1,
                tip_hash: h1,
            })
        );
    }

    #[test]
    fn anchor_rejects_restored_old_db_and_empty_db() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let key = [0x22u8; 32];
        let anchor = MemAnchor::new(AnchorLoad::NotFound);
        let db = AuditDb::open_keyed_with_anchor(&dir.path().join("audit.db"), key, anchor.clone())
            .unwrap();
        db.append([1u8; 32], "a", 0, [0u8; 32], 10).unwrap();

        // Anchor is ahead of DB -> rollback detected.
        *anchor.state.lock().unwrap() = AnchorLoad::Found(AuditTipAnchorState {
            tip_seq: 5,
            tip_hash: [0x99u8; 32],
        });
        assert!(matches!(
            db.verify_integrity(),
            Err(NodeError::AuditIntegrity(_))
        ));

        // Empty DB with existing anchor -> integrity failure.
        let empty_dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(empty_dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let empty_db =
            AuditDb::open_keyed_with_anchor(&empty_dir.path().join("audit.db"), key, anchor)
                .unwrap();
        assert!(matches!(
            empty_db.verify_integrity(),
            Err(NodeError::AuditIntegrity(_))
        ));
    }

    #[test]
    fn anchor_rejects_rewritten_longer_chain() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let key = [0x33u8; 32];
        let anchor = MemAnchor::new(AnchorLoad::NotFound);
        let db = AuditDb::open_keyed_with_anchor(&dir.path().join("audit.db"), key, anchor.clone())
            .unwrap();
        db.append([1u8; 32], "a", 0, [0u8; 32], 10).unwrap();
        db.append([1u8; 32], "b", 0, [0u8; 32], 20).unwrap();

        // Anchor points at seq 0 with a DIFFERENT hash even though DB is longer (tip seq 1).
        *anchor.state.lock().unwrap() = AnchorLoad::Found(AuditTipAnchorState {
            tip_seq: 0,
            tip_hash: [0xAAu8; 32],
        });
        assert!(matches!(
            db.verify_integrity(),
            Err(NodeError::AuditIntegrity(_))
        ));
    }

    #[test]
    fn locked_keyring_reports_unavailable_not_tampering() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let key = [0x44u8; 32];
        let anchor = MemAnchor::new(AnchorLoad::Unavailable("keyring locked".into()));
        let db =
            AuditDb::open_keyed_with_anchor(&dir.path().join("audit.db"), key, anchor).unwrap();
        assert!(matches!(
            db.verify_integrity(),
            Err(NodeError::AuditAnchorUnavailable(_))
        ));
    }

    #[test]
    fn anchor_paired_file_rollback_limitation() {
        // Demonstrates why a file-backed `audit.tip` cannot detect paired rollback when
        // both `audit.db` and `audit.tip` are restored together from an older snapshot.
        // Desktop `ofod` uses an OS-keyring-backed anchor stored outside `<data_dir>`.
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let db_path = dir.path().join("audit.db");
        let tip_path = dir.path().join("audit.tip");
        let key = [0x66u8; 32];
        let env: Arc<dyn NodeKeyEnvelope> = Arc::new(XorTestEnvelope {
            corrupt_unwrap: false,
        });
        let anchor = Arc::new(EnvelopeAuditTipAnchor::new(tip_path.clone(), env.clone()));
        let db = AuditDb::open_keyed_with_anchor(&db_path, key, anchor).unwrap();
        db.append([1u8; 32], "op.one", 0, [0u8; 32], 10).unwrap();
        // Drop before snapshotting so SQLite checkpoints WAL into `audit.db`.
        drop(db);

        let saved_db = std::fs::read(&db_path).unwrap();
        let saved_tip = std::fs::read(&tip_path).unwrap();

        let anchor2 = Arc::new(EnvelopeAuditTipAnchor::new(tip_path.clone(), env.clone()));
        let db2 = AuditDb::open_keyed_with_anchor(&db_path, key, anchor2).unwrap();
        db2.append([1u8; 32], "op.two", 0, [0u8; 32], 20).unwrap();
        drop(db2);

        // Restore BOTH files together -> currently NOT detected by file-backed fallback.
        std::fs::write(&db_path, saved_db).unwrap();
        std::fs::write(&tip_path, saved_tip).unwrap();
        let reopened_anchor = Arc::new(EnvelopeAuditTipAnchor::new(tip_path, env));
        let reopened = AuditDb::open_keyed_with_anchor(&db_path, key, reopened_anchor).unwrap();
        assert!(reopened.verify_integrity().is_ok());
    }

    #[test]
    fn anchor_missing_with_existing_entries_is_integrity_error() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let path = dir.path().join("audit.db");
        let key = [0x77u8; 32];
        let anchor = MemAnchor::new(AnchorLoad::NotFound);
        let db = AuditDb::open_keyed_with_anchor(&path, key, anchor.clone()).unwrap();
        db.append([1u8; 32], "op.one", 0, [0u8; 32], 10).unwrap();

        // Remove the anchor while DB entries remain -> Integrity error + latched.
        *anchor.state.lock().unwrap() = AnchorLoad::NotFound;
        assert!(matches!(
            db.verify_integrity(),
            Err(NodeError::AuditIntegrity(_))
        ));
        assert!(db.integrity_failure().is_some());
    }

    #[test]
    fn anchor_concurrent_appends_preserve_matching_tip() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let path = dir.path().join("audit.db");
        let key = [0x99u8; 32];
        let anchor = MemAnchor::new(AnchorLoad::NotFound);
        let db = Arc::new(AuditDb::open_keyed_with_anchor(&path, key, anchor.clone()).unwrap());

        let mut handles = Vec::new();
        for t in 0..4u8 {
            let db_c = Arc::clone(&db);
            handles.push(std::thread::spawn(move || {
                for i in 0..10u64 {
                    db_c.append([t; 32], "concurrent.op", 0, [t; 32], i)
                        .unwrap();
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }

        let report = db.verify_integrity().unwrap();
        assert_eq!(report.entry_count, 40);
        assert_eq!(
            anchor.get(),
            AnchorLoad::Found(AuditTipAnchorState {
                tip_seq: report.tip_seq.unwrap(),
                tip_hash: report.tip_hash,
            })
        );
    }

    #[test]
    fn anchor_corrupt_payload_reports_integrity_not_unavailable() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let db_path = dir.path().join("audit.db");
        let tip_path = dir.path().join("audit.tip");
        let key = [0xAAu8; 32];
        std::fs::write(&tip_path, b"corrupt-bytes").unwrap();
        std::fs::set_permissions(&tip_path, std::fs::Permissions::from_mode(0o600)).unwrap();

        let env: Arc<dyn NodeKeyEnvelope> = Arc::new(XorTestEnvelope {
            corrupt_unwrap: true,
        });
        let anchor = Arc::new(EnvelopeAuditTipAnchor::new(tip_path, env));
        let db = AuditDb::open_keyed_with_anchor(&db_path, key, anchor).unwrap();
        assert!(matches!(
            db.verify_integrity(),
            Err(NodeError::AuditIntegrity(_))
        ));
    }

    #[test]
    fn anchor_store_failure_after_commit_returns_ok_and_records_sync_error() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let path = dir.path().join("audit.db");
        let key = [0xBBu8; 32];
        let anchor = MemAnchor::new(AnchorLoad::NotFound);
        let db = AuditDb::open_keyed_with_anchor(&path, key, anchor.clone()).unwrap();

        let (s0, h0) = db.append([1u8; 32], "ok.op", 0, [0u8; 32], 10).unwrap();
        *anchor.fail_store.lock().unwrap() = true;
        // Must return Ok because the row IS committed in SQLite, AND mark restricted so
        // new Actions are refused until a retry re-syncs the anchor.
        let (s1, h1) = db
            .append([1u8; 32], "sync.fail.op", 0, [0u8; 32], 20)
            .unwrap();
        assert_eq!(s1, s0 + 1);
        assert!(db.anchor_sync_error().is_some());
        assert!(db.is_restricted());
        assert!(matches!(db.health(), AuditHealthState::Unavailable(_)));
        assert_eq!(
            anchor.get(),
            AnchorLoad::Found(AuditTipAnchorState {
                tip_seq: s0,
                tip_hash: h0,
            })
        );

        // Once the anchor recovers, verify_integrity advances it cleanly (crash-ahead)
        // and clears both anchor_sync_error and the restricted Unavailable state.
        *anchor.fail_store.lock().unwrap() = false;
        let report = db.verify_integrity().unwrap();
        assert_eq!(report.tip_seq, Some(s1));
        assert!(db.anchor_sync_error().is_none());
        assert!(!db.is_restricted());
        assert_eq!(db.health(), AuditHealthState::Ok);
        assert_eq!(
            anchor.get(),
            AnchorLoad::Found(AuditTipAnchorState {
                tip_seq: s1,
                tip_hash: h1,
            })
        );
    }

    #[test]
    fn unavailable_recovers_on_retry_but_failed_requires_rotation() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let path = dir.path().join("audit.db");
        let key = [0xCCu8; 32];
        let anchor = MemAnchor::new(AnchorLoad::Unavailable("keyring locked".into()));
        let db = AuditDb::open_keyed_with_anchor(&path, key, anchor.clone()).unwrap();

        // Unavailable state clears automatically when a retry succeeds.
        assert!(matches!(
            db.verify_integrity(),
            Err(NodeError::AuditAnchorUnavailable(_))
        ));
        assert!(matches!(db.health(), AuditHealthState::Unavailable(_)));
        *anchor.state.lock().unwrap() = AnchorLoad::NotFound;
        assert!(db.verify_integrity().is_ok());
        assert_eq!(db.health(), AuditHealthState::Ok);

        // Failed state does NOT auto-clear and preserves evidence on rotation.
        db.append([1u8; 32], "before.failure", 0, [0u8; 32], 10)
            .unwrap();
        *anchor.state.lock().unwrap() = AnchorLoad::NotFound;
        assert!(matches!(
            db.verify_integrity(),
            Err(NodeError::AuditIntegrity(_))
        ));
        assert!(matches!(db.health(), AuditHealthState::Failed(_)));

        let ack_by = [0x42u8; 32];
        let archive = db.rotate_after_failure(ack_by, 99).unwrap();
        assert!(archive.exists());
        assert_eq!(db.health(), AuditHealthState::Ok);
        assert!(db.verify_integrity().is_ok());
        let entries = db.list_entries(10, None).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].capability, "audit.chain_rotated");
        assert_eq!(entries[0].actor_node_id, ack_by);
    }

    #[test]
    fn two_data_dirs_under_one_user_have_scoped_anchors() {
        // Two separate nodes/data directories under one OS user keep isolated anchors keyed
        // by node display_id and never overwrite each other.
        let root = tempfile::tempdir().unwrap();
        let dir_a = root.path().join("node-a");
        let dir_b = root.path().join("node-b");
        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&dir_b).unwrap();
        std::fs::set_permissions(&dir_a, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::set_permissions(&dir_b, std::fs::Permissions::from_mode(0o700)).unwrap();

        let shared_store: Arc<Mutex<std::collections::BTreeMap<String, AuditTipAnchorState>>> =
            Arc::new(Mutex::new(std::collections::BTreeMap::new()));

        struct ScopedAnchor {
            key: String,
            store: Arc<Mutex<std::collections::BTreeMap<String, AuditTipAnchorState>>>,
        }
        impl AuditTipAnchor for ScopedAnchor {
            fn load(&self) -> AnchorLoad {
                match self.store.lock().unwrap().get(&self.key) {
                    Some(v) => AnchorLoad::Found(*v),
                    None => AnchorLoad::NotFound,
                }
            }
            fn store(&self, state: &AuditTipAnchorState) -> Result<(), NodeError> {
                self.store.lock().unwrap().insert(self.key.clone(), *state);
                Ok(())
            }
        }

        let db_a = AuditDb::open_keyed_with_anchor(
            &dir_a.join("audit.db"),
            [0xA1u8; 32],
            Arc::new(ScopedAnchor {
                key: "audit-tip:node-a".into(),
                store: Arc::clone(&shared_store),
            }),
        )
        .unwrap();
        let db_b = AuditDb::open_keyed_with_anchor(
            &dir_b.join("audit.db"),
            [0xB2u8; 32],
            Arc::new(ScopedAnchor {
                key: "audit-tip:node-b".into(),
                store: Arc::clone(&shared_store),
            }),
        )
        .unwrap();

        let (sa, ha) = db_a.append([1u8; 32], "a.op0", 0, [0u8; 32], 10).unwrap();
        let (sa2, ha2) = db_a.append([1u8; 32], "a.op1", 0, [0u8; 32], 20).unwrap();
        let (sb, hb) = db_b.append([2u8; 32], "b.op0", 0, [0u8; 32], 30).unwrap();
        assert_ne!(sa2, sb);
        assert_ne!(ha, hb);

        assert!(db_a.verify_integrity().is_ok());
        assert!(db_b.verify_integrity().is_ok());
        let map = shared_store.lock().unwrap();
        assert_eq!(map.get("audit-tip:node-a").unwrap().tip_seq, sa2);
        assert_eq!(map.get("audit-tip:node-a").unwrap().tip_hash, ha2);
        assert_eq!(map.get("audit-tip:node-b").unwrap().tip_seq, sb);
        assert_eq!(map.get("audit-tip:node-b").unwrap().tip_hash, hb);
        let _ = sa;
    }

    #[test]
    fn rollback_then_kill_then_restart_stays_failed() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let db_path = dir.path().join("audit.db");
        let key = [0xEEu8; 32];
        let anchor = MemAnchor::new(AnchorLoad::NotFound);

        // Build a 2-entry DB, snapshot after entry 0, then advance to entry 1.
        let db0 = AuditDb::open_keyed_with_anchor(&db_path, key, anchor.clone()).unwrap();
        db0.append([1u8; 32], "op.zero", 0, [0u8; 32], 10).unwrap();
        drop(db0);
        let old_db = std::fs::read(&db_path).unwrap();

        let db1 = AuditDb::open_keyed_with_anchor(&db_path, key, anchor.clone()).unwrap();
        let (s1, h1) = db1.append([1u8; 32], "op.one", 0, [0u8; 32], 20).unwrap();
        drop(db1);

        // Roll back audit.db while external anchor remains at s1.
        std::fs::write(&db_path, old_db).unwrap();
        let rolled = AuditDb::open_keyed_with_anchor(&db_path, key, anchor.clone()).unwrap();
        assert!(matches!(
            rolled.verify_integrity(),
            Err(NodeError::AuditIntegrity(_))
        ));
        assert!(matches!(rolled.health(), AuditHealthState::Failed(_)));

        // Trigger a Kill audit append while Failed -> anchor MUST remain frozen at (s1, h1).
        rolled
            .append([1u8; 32], "control.kill", 0, [0u8; 32], 30)
            .unwrap();
        assert_eq!(
            anchor.get(),
            AnchorLoad::Found(AuditTipAnchorState {
                tip_seq: s1,
                tip_hash: h1,
            })
        );
        drop(rolled);

        // Restart -> MUST still detect Failed!
        let restarted = AuditDb::open_keyed_with_anchor(&db_path, key, anchor).unwrap();
        assert!(matches!(
            restarted.verify_integrity(),
            Err(NodeError::AuditIntegrity(_))
        ));
        assert!(matches!(restarted.health(), AuditHealthState::Failed(_)));
    }

    #[test]
    fn rotate_after_failure_refused_unless_failed() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let path = dir.path().join("audit.db");
        let key = [0xF1u8; 32];
        let anchor = MemAnchor::new(AnchorLoad::NotFound);
        let db = AuditDb::open_keyed_with_anchor(&path, key, anchor.clone()).unwrap();

        // Refused on Ok.
        assert!(matches!(
            db.rotate_after_failure([1u8; 32], 1),
            Err(NodeError::InvalidArgument(_))
        ));

        // Refused on Unavailable.
        *anchor.state.lock().unwrap() = AnchorLoad::Unavailable("locked".into());
        assert!(matches!(
            db.verify_integrity(),
            Err(NodeError::AuditAnchorUnavailable(_))
        ));
        assert!(matches!(
            db.rotate_after_failure([1u8; 32], 2),
            Err(NodeError::AuditAnchorUnavailable(_))
        ));
    }

    #[test]
    fn interrupted_rotation_missing_db_stays_failed_until_completed() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let db_path = dir.path().join("audit.db");
        let archive_path = dir.path().join("audit.failed.123.db");
        let key = [0xF2u8; 32];
        let anchor = MemAnchor::new(AnchorLoad::NotFound);

        let db = AuditDb::open_keyed_with_anchor(&db_path, key, anchor.clone()).unwrap();
        let (s0, h0) = db
            .append([1u8; 32], "before.crash", 0, [0u8; 32], 10)
            .unwrap();
        drop(db);

        // Simulate a crash right after archiving audit.db, before the new chain and anchor exist.
        std::fs::rename(&db_path, &archive_path).unwrap();
        assert!(archive_path.exists());
        assert!(!db_path.exists());
        assert_eq!(
            anchor.get(),
            AnchorLoad::Found(AuditTipAnchorState {
                tip_seq: s0,
                tip_hash: h0,
            })
        );

        // Reopening MUST stay Failed (empty DB while external anchor exists).
        let reopened = AuditDb::open_keyed_with_anchor(&db_path, key, anchor.clone()).unwrap();
        assert!(matches!(
            reopened.verify_integrity(),
            Err(NodeError::AuditIntegrity(_))
        ));
        assert!(matches!(reopened.health(), AuditHealthState::Failed(_)));

        // Completing rotation recovers cleanly, writes audit.chain_rotated, and updates anchor.
        let ack_by = [0x77u8; 32];
        let second_archive = reopened.rotate_after_failure(ack_by, 99).unwrap();
        assert!(second_archive.exists());
        assert_eq!(reopened.health(), AuditHealthState::Ok);
        assert!(reopened.verify_integrity().is_ok());
        let entries = reopened.list_entries(10, None).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].capability, "audit.chain_rotated");
        assert_eq!(entries[0].actor_node_id, ack_by);
    }

    #[test]
    fn rollback_lock_keyring_kill_unlock_verify_stays_failed() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let db_path = dir.path().join("audit.db");
        let key = [0xF3u8; 32];
        let anchor = MemAnchor::new(AnchorLoad::NotFound);

        // Snapshot after entry 0, then advance DB + anchor to entry 1.
        let db0 = AuditDb::open_keyed_with_anchor(&db_path, key, anchor.clone()).unwrap();
        db0.append([1u8; 32], "op.zero", 0, [0u8; 32], 10).unwrap();
        drop(db0);
        let old_db = std::fs::read(&db_path).unwrap();

        let db1 = AuditDb::open_keyed_with_anchor(&db_path, key, anchor.clone()).unwrap();
        let (s1, h1) = db1.append([1u8; 32], "op.one", 0, [0u8; 32], 20).unwrap();
        drop(db1);

        // Roll back audit.db while locking the keyring (Unavailable).
        std::fs::write(&db_path, old_db).unwrap();
        let saved_tip = AuditTipAnchorState {
            tip_seq: s1,
            tip_hash: h1,
        };
        *anchor.state.lock().unwrap() = AnchorLoad::Unavailable("keyring locked".into());

        let db = AuditDb::open_keyed_with_anchor(&db_path, key, anchor.clone()).unwrap();
        assert!(matches!(
            db.verify_integrity(),
            Err(NodeError::AuditAnchorUnavailable(_))
        ));
        assert!(matches!(db.health(), AuditHealthState::Unavailable(_)));

        // Send Kill while Unavailable -> MUST NOT overwrite the anchor.
        db.append([1u8; 32], "control.kill", 0, [0u8; 32], 30)
            .unwrap();
        assert!(matches!(anchor.get(), AnchorLoad::Unavailable(_)));

        // Unlock keyring -> restoring the pre-lock tip -> verify MUST report Failed!
        *anchor.state.lock().unwrap() = AnchorLoad::Found(saved_tip);
        assert!(matches!(
            db.verify_integrity(),
            Err(NodeError::AuditIntegrity(_))
        ));
        assert!(matches!(db.health(), AuditHealthState::Failed(_)));
    }

    #[test]
    fn interrupted_rotation_new_chain_without_anchor_update_keeps_both_archives() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let db_path = dir.path().join("audit.db");
        let key = [0xF4u8; 32];
        let anchor = MemAnchor::new(AnchorLoad::NotFound);

        let db = AuditDb::open_keyed_with_anchor(&db_path, key, anchor.clone()).unwrap();
        let (s0, h0) = db.append([1u8; 32], "op.zero", 0, [0u8; 32], 10).unwrap();
        let (_s1, _h1) = db.append([1u8; 32], "op.one", 0, [0u8; 32], 20).unwrap();

        // Trigger Failed state so first rotation runs.
        *anchor.state.lock().unwrap() = AnchorLoad::Found(AuditTipAnchorState {
            tip_seq: 9,
            tip_hash: [0xABu8; 32],
        });
        assert!(matches!(
            db.verify_integrity(),
            Err(NodeError::AuditIntegrity(_))
        ));

        let ack_by = [0x77u8; 32];
        let first_archive = db.rotate_after_failure(ack_by, 50).unwrap();
        assert!(first_archive.exists());
        let first_bytes = std::fs::read(&first_archive).unwrap();

        // Simulate crash: new chain exists on disk, but anchor still holds the old tip.
        *anchor.state.lock().unwrap() = AnchorLoad::Found(AuditTipAnchorState {
            tip_seq: s0,
            tip_hash: h0,
        });
        assert!(matches!(
            db.verify_integrity(),
            Err(NodeError::AuditIntegrity(_))
        ));
        assert!(matches!(db.health(), AuditHealthState::Failed(_)));

        // Second rotation MUST succeed without overwriting the first archive.
        let second_archive = db.rotate_after_failure(ack_by, 60).unwrap();
        assert_ne!(first_archive, second_archive);
        assert!(first_archive.exists());
        assert!(second_archive.exists());
        assert_eq!(std::fs::read(&first_archive).unwrap(), first_bytes);
        assert_eq!(db.health(), AuditHealthState::Ok);
        assert!(db.verify_integrity().is_ok());
    }
}
