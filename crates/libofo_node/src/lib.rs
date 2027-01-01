//! `libofo_node`: core Node identity, sleep-counting clock, role-gated SQLite stores,
//! split `0600` local IPC servers, and pluggable runtime hooks.

pub mod clock;
pub mod db;
pub mod display;
pub mod error;
pub mod identity;
pub mod ipc;
pub mod runtime;
pub mod settings;
pub mod transport;
#[cfg(feature = "voice")]
pub mod voice;

pub use clock::{
    BoottimeClockSource, BoottimeInstant, CONFIRMATION_CHALLENGE_TTL_MS, ClockSource,
    DEFAULT_KEEPALIVE_INTERVAL_MS, DEFAULT_KILL_ACK_TIMEOUT_MS, DEFAULT_SESSION_IDLE_TIMEOUT_MS,
    FILE_REF_TTL_MS, FRESHNESS_TOKEN_REFRESH_MS, FRESHNESS_TOKEN_TTL_MS,
    MAX_PENDING_CHALLENGES_PER_CONTROLLER, ManualClockSource, PAIRING_WINDOW_TTL_MS,
    boottime_now_ms,
};
pub use db::{
    AliasRecord, AnchorLoad, AuditDb, AuditHealthState, AuditIntegrityReport, AuditTipAnchor,
    AuditTipAnchorState, ControllerDb, EnvelopeAuditTipAnchor, GrantPolicy, NodeState, OtpRecord,
    PairedControllerRecord, PeerEndpoint, PeerRecord, ProfileRecord, StoredAuditEntry, TargetDb,
    Visibility,
};
pub use display::{
    NODE_ID_WORD_COUNT, mentions_local_target, node_id_phrase, node_id_words, peer_label_or_short,
    peer_matches_ident, resolve_peer_identities, short_node_id,
};
pub use error::NodeError;
pub use identity::{
    Keystore, NodeIdentity, NodeKeyEnvelope, check_file_mode_0600, ensure_secure_dir,
};
#[cfg(feature = "voice")]
pub use ipc::ControlVoiceSlots;
pub use ipc::{
    ADMIN_SOCK_ENV, ADMIN_SOCK_NAME, AdminServer, CONTROL_SOCK_ENV, CONTROL_SOCK_NAME,
    ControlServer, IpcClient, IpcSocketPaths, MAX_UNIX_SOCKET_PATH_LEN, VoiceConfigureCallback,
    admin_ops, build_admin_frame, check_unix_socket_path_len, ensure_secure_ipc_dir,
    resolve_ipc_socket_paths, resolve_ipc_socket_paths_from_env, verify_secure_ipc_socket,
};
pub use runtime::{
    AdminMutation, AuditAnchorFactory, BoxFuture, CommandContext, DefaultCommandHandler,
    DefaultPairingHandler, DenyLocalAuth, DiscoveryObserver, DiscoveryStatus, FnLocalAuth,
    FreshLocalAuth, LocalAuthContext, LocalCommandHandler, NodeLock, NodeMode, NodeRuntime,
    NoopDiscoveryObserver, OfoNode, OfoNodeRuntime, OfoNodeRuntimeBuilder, OtpEnrollmentInfo,
    PairingHandler, PairingSessionInfo, PeerProbeResult, PendingSasInfo, PolkitLocalAuth,
    RestrictiveLocalAuth, SameUidLocalAuth, probe_peers,
};
pub use settings::NodeSettings;
pub use transport::{
    BoundPortInfo, ControllerSession, ControllerSessionConfig,
    DEFAULT_HAPPY_EYEBALLS_HEAD_START_MS, DEFAULT_HAPPY_EYEBALLS_MAX_PROBES,
    DEFAULT_HAPPY_EYEBALLS_PROBE_TIMEOUT_MS, DEFAULT_HAPPY_EYEBALLS_TOTAL_BUDGET_MS,
    DEFAULT_NEGATIVE_CACHE_MAX_ENTRIES, DEFAULT_NEGATIVE_CACHE_TTL_MS, DISCOVERY_TAG_DOMAIN,
    DISCOVERY_TAG_LEN, DISCOVERY_TAG_TXT_KEY, DiscoveredEndpoint, EphemeralMdnsIdentity,
    FALLBACK_PORT_MAX, FALLBACK_PORT_MIN, FnSasApproval, HANDSHAKE_TIMEOUT_MS, HappyEyeballsConfig,
    IkSession, IpHandshakeRateLimiter, MdnsAdvertiser, MdnsBrowser, NegativeEndpointCache,
    OFO_MDNS_SERVICE_TYPE, PairingCoordinator, PairingOutcome, PersistedTransportConfig,
    QrPairingPayload, RejectSasApproval, SasApprovalHook, TRANSPORT_CONFIG_NAME, TargetTcpListener,
    TransportError, WarmDiscoveryCache, bind_target_tcp_listener, build_txt_properties,
    build_txt_properties_with_tag, cache_peer_grants, cached_peer_capabilities, cached_peer_grants,
    cached_peer_manifest_hash, canonicalize_ephemeral_label, classify_connect_io_error,
    clear_peer_capabilities_if_unknown, connect_ik, connect_ik_happy_eyeballs,
    derive_discovery_tag, dispatch_kill_resilient, is_local_or_private_ip,
    open_session_happy_eyeballs, pair_with_qr, pair_with_short_code, parse_discovery_tag_hex,
    resolve_advertisable_lan_addrs, upgrade_to_noise_framed,
};
#[cfg(feature = "voice")]
pub use voice::{
    DrainedCapture, HeardDispatchedPreview, MAX_CAPTURE_DURATION_MS, VoiceCaptureHook,
    VoiceControlEvent, VoiceController, VoiceSessionError, VoiceStopProcessor, VoiceStopResult,
    VoiceWakeWordHook, voice_ops,
};
