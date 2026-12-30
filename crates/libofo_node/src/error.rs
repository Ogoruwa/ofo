//! Error types for `libofo_node`.

use std::io;

use ofo_catalog::CatalogError;
use ofo_proto::ProtoError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum NodeError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),

    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    #[error("protocol error: {0}")]
    Proto(#[from] ProtoError),

    #[error("catalog error: {0}")]
    Catalog(#[from] CatalogError),

    #[error("Noise error: {0}")]
    Noise(#[from] snow::Error),

    #[error("keystore error: {0}")]
    Keystore(String),

    #[error("unsafe file or directory permissions on {path}: mode {mode:04o}")]
    UnsafePermissions { path: String, mode: u32 },

    #[error("role violation: {0}")]
    RoleDenied(String),

    #[error("local authentication failed: {0}")]
    LocalAuthDenied(String),

    #[error("peer not found: {0}")]
    PeerNotFound(String),

    #[error("invalid argument: {0}")]
    InvalidArgument(String),

    #[error("daemon lock held: {0}")]
    AlreadyRunning(String),

    #[error("IPC error: {0}")]
    Ipc(String),

    #[error("audit integrity failure: {0}")]
    AuditIntegrity(String),

    #[error("audit anchor unavailable (unlock OS keyring and retry): {0}")]
    AuditAnchorUnavailable(String),
}
