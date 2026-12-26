//! `libofo_node`: core Node identity, sleep-counting clock, role-gated SQLite stores,
//! split `0600` local IPC servers, and pluggable runtime hooks.

pub mod clock;
pub mod db;
pub mod error;
pub mod identity;
pub mod ipc;
pub mod runtime;
pub mod transport;

pub use clock::{
    BoottimeClockSource, BoottimeInstant, CONFIRMATION_CHALLENGE_TTL_MS, ClockSource,
    DEFAULT_KEEPALIVE_INTERVAL_MS, DEFAULT_KILL_ACK_TIMEOUT_MS, DEFAULT_SESSION_IDLE_TIMEOUT_MS,
    FILE_REF_TTL_MS, FRESHNESS_TOKEN_REFRESH_MS, FRESHNESS_TOKEN_TTL_MS,
    MAX_PENDING_CHALLENGES_PER_CONTROLLER, ManualClockSource, PAIRING_WINDOW_TTL_MS,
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
    DenyLocalAuth, DiscoveryObserver, DiscoveryStatus, FnLocalAuth, FreshLocalAuth,
    LocalAuthContext, LocalCommandHandler, NodeLock, NodeMode, NodeRuntime, NoopDiscoveryObserver,
    OfoNode, OfoNodeRuntime, OfoNodeRuntimeBuilder, PairingHandler, PairingSessionInfo,
    PendingSasInfo, PolkitLocalAuth, SameUidLocalAuth,
};
pub use transport::{
    BoundPortInfo, ControllerSession, ControllerSessionConfig,
    DEFAULT_HAPPY_EYEBALLS_HEAD_START_MS, DEFAULT_HAPPY_EYEBALLS_MAX_PROBES,
    DEFAULT_HAPPY_EYEBALLS_PROBE_TIMEOUT_MS, DEFAULT_HAPPY_EYEBALLS_TOTAL_BUDGET_MS,
    DEFAULT_NEGATIVE_CACHE_MAX_ENTRIES, DEFAULT_NEGATIVE_CACHE_TTL_MS, DiscoveredEndpoint,
    EphemeralMdnsIdentity, FALLBACK_PORT_MAX, FALLBACK_PORT_MIN, FnSasApproval,
    HANDSHAKE_TIMEOUT_MS, HappyEyeballsConfig, IkSession, IpHandshakeRateLimiter, MdnsAdvertiser,
    MdnsBrowser, NegativeEndpointCache, OFO_MDNS_SERVICE_TYPE, PairingCoordinator, PairingOutcome,
    PersistedTransportConfig, QrPairingPayload, RejectSasApproval, SasApprovalHook,
    TRANSPORT_CONFIG_NAME, TargetTcpListener, TransportError, WarmDiscoveryCache,
    bind_target_tcp_listener, build_txt_properties, classify_connect_io_error, connect_ik,
    connect_ik_happy_eyeballs, dispatch_kill_resilient, is_local_or_private_ip,
    open_session_happy_eyeballs, pair_with_qr, pair_with_short_code,
    resolve_advertisable_lan_addrs, upgrade_to_noise_framed,
};
