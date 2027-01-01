//! Encrypted Node-to-Node LAN TCP transport (`Noise_IK`), port fallback, and rate limiting.

pub mod config;
pub mod discovery;
pub mod error;
pub mod ik;
pub mod listener;
pub mod pairing;
pub mod session;

pub use config::{
    BoundPortInfo, DEFAULT_RATE_LIMIT_MAX_FAILURES, DEFAULT_RATE_LIMIT_WINDOW_MS,
    FALLBACK_PORT_MAX, FALLBACK_PORT_MIN, HANDSHAKE_TIMEOUT_MS, IpHandshakeRateLimiter,
    PersistedTransportConfig, TRANSPORT_CONFIG_NAME, bind_target_tcp_listener,
};
pub use discovery::{
    DEFAULT_HAPPY_EYEBALLS_HEAD_START_MS, DEFAULT_HAPPY_EYEBALLS_MAX_PROBES,
    DEFAULT_HAPPY_EYEBALLS_PROBE_TIMEOUT_MS, DEFAULT_HAPPY_EYEBALLS_TOTAL_BUDGET_MS,
    DEFAULT_NEGATIVE_CACHE_MAX_ENTRIES, DEFAULT_NEGATIVE_CACHE_TTL_MS, DISCOVERY_TAG_DOMAIN,
    DISCOVERY_TAG_LEN, DISCOVERY_TAG_TXT_KEY, DiscoveredEndpoint, EphemeralMdnsIdentity,
    HappyEyeballsConfig, MAX_WARM_DISCOVERY_SERVICES, MdnsAdvertiser, MdnsBrowser,
    NegativeEndpointCache, OFO_MDNS_SERVICE_TYPE, WarmDiscoveryCache, build_txt_properties,
    build_txt_properties_with_tag, canonicalize_ephemeral_label, connect_ik_happy_eyeballs,
    connect_tcp_local, derive_discovery_tag, expand_link_local_scope_ids, is_local_or_private_ip,
    open_session_happy_eyeballs, parse_discovery_tag_hex, resolve_advertisable_lan_addrs,
};
pub use error::{TransportError, classify_connect_io_error};
pub use ik::{IkSession, connect_ik, upgrade_to_noise_framed};
pub use listener::TargetTcpListener;
pub use pairing::{
    FnSasApproval, PairingCoordinator, PairingOutcome, QrPairingPayload, RejectSasApproval,
    SasApprovalHook, pair_with_qr, pair_with_short_code,
};
pub use session::{
    ControllerSession, ControllerSessionConfig, cache_peer_grants, cached_peer_capabilities,
    cached_peer_grants, cached_peer_manifest_hash, clear_peer_capabilities_if_unknown,
    dispatch_kill_resilient,
};
