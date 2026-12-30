//! Separate SQLite databases (`controller.db`, `target.db`, `audit.db`).
//!
//! Controller and Target never share mutable state or a single database file.

pub mod audit;
pub mod controller;
pub mod target;

use std::fs::{self, OpenOptions};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

use rusqlite::Connection;

use crate::error::NodeError;
use crate::identity::ensure_secure_dir;

pub use audit::{
    AnchorLoad, AuditDb, AuditHealthState, AuditIntegrityReport, AuditTipAnchor,
    AuditTipAnchorState, EnvelopeAuditTipAnchor, StoredAuditEntry,
};
pub use controller::{AliasRecord, ControllerDb, PeerEndpoint, PeerRecord, ProfileRecord};
pub use target::{GrantPolicy, NodeState, OtpRecord, PairedControllerRecord, TargetDb, Visibility};

/// Opens a SQLite database with `0600` file permissions, WAL mode, `FULL` sync, and foreign keys.
pub(crate) fn open_secure_sqlite(path: &Path) -> Result<Connection, NodeError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        ensure_secure_dir(parent)?;
    }

    if !path.exists() {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?;
    } else {
        let mode = fs::metadata(path)?.permissions().mode() & 0o777;
        if mode & 0o077 != 0 {
            return Err(NodeError::UnsafePermissions {
                path: path.display().to_string(),
                mode,
            });
        }
    }

    let conn = Connection::open(path)?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = FULL;
         PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;",
    )?;

    // Ensure any WAL/SHM sidecar files remain owner-only via secure parent dir and 0600 main db.
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(conn)
}

pub(crate) fn blob_to_32(bytes: &[u8], field: &str) -> Result<[u8; 32], NodeError> {
    bytes.try_into().map_err(|_| {
        NodeError::InvalidArgument(format!(
            "expected 32 bytes for {field}, got {}",
            bytes.len()
        ))
    })
}
