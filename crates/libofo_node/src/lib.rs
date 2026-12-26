//! `libofo_node`: core Node identity, sleep-counting clock, role-gated SQLite stores,
//! split `0600` local IPC servers, and pluggable runtime hooks.

pub mod clock;
pub mod db;
pub mod error;
pub mod identity;
pub mod ipc;
pub mod runtime;

pub use clock::{
    BoottimeInstant, CONFIRMATION_CHALLENGE_TTL_MS, FILE_REF_TTL_MS, FRESHNESS_TOKEN_REFRESH_MS,
    FRESHNESS_TOKEN_TTL_MS, MAX_PENDING_CHALLENGES_PER_CONTROLLER, PAIRING_WINDOW_TTL_MS,
    boottime_now_ms,
};
pub use db::{
    AliasRecord, AuditDb, AuditIntegrityReport, ControllerDb, GrantPolicy, NodeState, OtpRecord,
    PairedControllerRecord, PeerEndpoint, PeerRecord, StoredAuditEntry, TargetDb, Visibility,
};
pub use error::NodeError;
pub use identity::{Keystore, NodeIdentity, check_file_mode_0600, ensure_secure_dir};
pub use ipc::{
    ADMIN_SOCK_NAME, AdminServer, CONTROL_SOCK_NAME, ControlServer, IpcClient, admin_ops,
    build_admin_frame,
};
pub use runtime::{
    AdminMutation, BoxFuture, CommandContext, DefaultCommandHandler, DefaultPairingHandler,
    DenyLocalAuth, FnLocalAuth, FreshLocalAuth, LocalAuthContext, LocalCommandHandler, NodeLock,
    NodeMode, NodeRuntime, OfoNode, OfoNodeRuntime, OfoNodeRuntimeBuilder, PairingHandler,
    PairingSessionInfo, PolkitLocalAuth, SameUidLocalAuth,
};
