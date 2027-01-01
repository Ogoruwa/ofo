//! Privacy-first mDNS discovery (`_ofo._tcp.local.`), sleep-counting negative endpoint
//! caching, and Happy-Eyeballs LAN reconnection that preserves waking cached IPs.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::net::{IpAddr, SocketAddr, SocketAddrV6};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use data_encoding::HEXLOWER;
use futures_util::StreamExt;
use futures_util::stream::FuturesUnordered;
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use ofo_proto::derive_node_id;
use ofo_proto::pb;
use subtle::ConstantTimeEq;
use tokio::net::TcpStream;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::{Instant as TokioInstant, sleep, sleep_until, timeout};
use zeroize::Zeroizing;

use crate::clock::{BoottimeClockSource, ClockSource};
use crate::db::Visibility;
use crate::error::NodeError;
use crate::runtime::{NodeMode, OfoNode};
use crate::transport::error::TransportError;
use crate::transport::ik::{IkSession, connect_ik};
use crate::transport::session::{ControllerSession, ControllerSessionConfig};

/// Canonical mDNS service type advertised by Discoverable Target/Dual Nodes.
pub const OFO_MDNS_SERVICE_TYPE: &str = "_ofo._tcp.local.";
/// Domain separation prefix (with trailing NUL separator) for keyed discovery tag derivation.
pub const DISCOVERY_TAG_DOMAIN: &[u8] = b"ofo-disc-v1\0";
/// Truncated byte length of the mDNS TXT `dt` discovery hint tag.
pub const DISCOVERY_TAG_LEN: usize = 8;
/// mDNS TXT record key carrying the hex-encoded rotating discovery hint tag.
pub const DISCOVERY_TAG_TXT_KEY: &str = "dt";
/// Head start given to the primary cached authenticated IP before launching mDNS probes (250–400 ms).
pub const DEFAULT_HAPPY_EYEBALLS_HEAD_START_MS: u64 = 300;
/// Maximum concurrent `Noise_IK` probes launched across warm mDNS candidates.
pub const DEFAULT_HAPPY_EYEBALLS_MAX_PROBES: usize = 8;
/// Per-probe handshake timeout for warm mDNS candidates.
pub const DEFAULT_HAPPY_EYEBALLS_PROBE_TIMEOUT_MS: u64 = 500;
/// Overall budget for a single Happy-Eyeballs connection attempt.
pub const DEFAULT_HAPPY_EYEBALLS_TOTAL_BUDGET_MS: u64 = 1_200;
/// Sleep-counting TTL for negative endpoint caching (`60 s`).
pub const DEFAULT_NEGATIVE_CACHE_TTL_MS: u64 = 60_000;
/// Maximum entries retained in [`NegativeEndpointCache`] to bound memory under LAN churn.
pub const DEFAULT_NEGATIVE_CACHE_MAX_ENTRIES: usize = 1_024;
/// Maximum distinct mDNS service instances retained in [`WarmDiscoveryCache`] to bound memory under mDNS floods.
pub const MAX_WARM_DISCOVERY_SERVICES: usize = 256;

/// Returns `true` strictly for loopback, RFC 1918 private IPv4, link-local, or IPv6 ULA (`fc00::/7`)
/// addresses—rejecting unspecified, multicast, broadcast, and public WAN addresses.
pub fn is_local_or_private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            !v4.is_unspecified()
                && !v4.is_multicast()
                && !v4.is_broadcast()
                && (v4.is_loopback() || v4.is_private() || v4.is_link_local())
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_local_or_private_ip(IpAddr::V4(v4));
            }
            !v6.is_unspecified()
                && !v6.is_multicast()
                && (v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local())
        }
    }
}

/// Expands an un-scoped IPv6 link-local address (`fe80::` with `scope_id == 0`) across active
/// non-loopback interface indices so Linux/Android/macOS/Windows connects do not fail with
/// `EINVAL`. Non-link-local and already-scoped addresses are returned unchanged.
pub fn expand_link_local_scope_ids(addr: SocketAddr) -> Vec<SocketAddr> {
    let SocketAddr::V6(v6) = addr else {
        return vec![addr];
    };
    if !v6.ip().is_unicast_link_local() || v6.scope_id() != 0 {
        return vec![addr];
    }
    let mut scope_ids = Vec::new();
    if let Ok(ifaces) = if_addrs::get_if_addrs() {
        for iface in ifaces {
            if iface.is_loopback() || !iface.ip().is_ipv6() {
                continue;
            }
            if let Some(idx) = iface.index
                && idx != 0
                && !scope_ids.contains(&idx)
            {
                scope_ids.push(idx);
            }
        }
    }
    if scope_ids.is_empty() {
        vec![addr]
    } else {
        scope_ids
            .into_iter()
            .map(|idx| SocketAddr::V6(SocketAddrV6::new(*v6.ip(), v6.port(), 0, idx)))
            .collect()
    }
}

/// Opens a local/LAN TCP connection (IPv4 or IPv6), failing closed for non-local addresses and
/// automatically attaching a `scope_id` for un-scoped IPv6 link-local (`fe80::`) addresses.
pub async fn connect_tcp_local(addr: SocketAddr) -> io::Result<(SocketAddr, TcpStream)> {
    if !is_local_or_private_ip(addr.ip()) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("Refusing non-local connection to {addr}: Ofo is strictly LAN-only."),
        ));
    }
    let candidates = expand_link_local_scope_ids(addr);
    let mut last_err = None;
    for cand in candidates {
        match TcpStream::connect(cand).await {
            Ok(stream) => return Ok((cand, stream)),
            Err(err) => last_err = Some(err),
        }
    }
    Err(last_err.unwrap_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no candidate addr")))
}

/// Enumerates active private/local LAN `SocketAddr`s for `bound_addr`.
///
/// When `bound_addr.ip()` is unspecified (`0.0.0.0` / `::`), returns all active non-loopback
/// private LAN interface addresses with `bound_addr.port()` (falling back to loopback if offline).
pub fn resolve_advertisable_lan_addrs(bound_addr: SocketAddr) -> Vec<SocketAddr> {
    if !bound_addr.ip().is_unspecified() {
        return vec![bound_addr];
    }
    let port = bound_addr.port();
    let mut non_loopback = Vec::new();
    let mut loopback = Vec::new();
    if let Ok(ifaces) = if_addrs::get_if_addrs() {
        for iface in ifaces {
            let ip = iface.ip();
            if !is_local_or_private_ip(ip) {
                continue;
            }
            if bound_addr.is_ipv4() && !ip.is_ipv4() {
                continue;
            }
            let cand = SocketAddr::new(ip, port);
            if ip.is_loopback() {
                if !loopback.contains(&cand) {
                    loopback.push(cand);
                }
            } else if !non_loopback.contains(&cand) {
                non_loopback.push(cand);
            }
        }
    }
    non_loopback.sort_by(|a, b| {
        a.is_ipv6()
            .cmp(&b.is_ipv6())
            .then_with(|| a.to_string().cmp(&b.to_string()))
    });
    if !non_loopback.is_empty() {
        non_loopback
    } else {
        // Never silently advertise 127.0.0.1 when bound to 0.0.0.0 — callers must fail closed
        // instead of emitting an unusable loopback QR code.
        let _ = loopback;
        Vec::new()
    }
}

/// Random ephemeral mDNS instance label and independent `.local.` SRV hostname.
///
/// Never embeds static `node_id`, `display_id`, OS details, or friendly device names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EphemeralMdnsIdentity {
    pub instance_label: String,
    pub srv_hostname: String,
}

impl EphemeralMdnsIdentity {
    /// Generates fresh, independent random instance and SRV hostname labels using OS CSPRNG.
    pub fn generate() -> Result<Self, TransportError> {
        let mut inst_bytes = [0u8; 8];
        let mut host_bytes = [0u8; 8];
        getrandom::getrandom(&mut inst_bytes)
            .map_err(|e| NodeError::InvalidArgument(format!("CSPRNG failed: {e}")))?;
        getrandom::getrandom(&mut host_bytes)
            .map_err(|e| NodeError::InvalidArgument(format!("CSPRNG failed: {e}")))?;
        if inst_bytes == host_bytes {
            getrandom::getrandom(&mut host_bytes)
                .map_err(|e| NodeError::InvalidArgument(format!("CSPRNG failed: {e}")))?;
        }
        let inst_hex = HEXLOWER.encode(&inst_bytes);
        let host_hex = HEXLOWER.encode(&host_bytes);
        Ok(Self {
            instance_label: format!("ofo-{inst_hex}"),
            srv_hostname: format!("ofo-{host_hex}.local."),
        })
    }

    /// Returns the full RFC 6763 instance name `<instance_label>._ofo._tcp.local.`.
    pub fn fullname(&self) -> String {
        format!("{}.{OFO_MDNS_SERVICE_TYPE}", self.instance_label)
    }
}

/// Canonicalizes an mDNS `ephemeral_label` or fullname before deriving a discovery tag:
/// trims whitespace, lowercases ASCII, and strips any trailing `._ofo._tcp.local.` / `.local.` / `.`.
pub fn canonicalize_ephemeral_label(raw: &str) -> String {
    let mut s = raw.trim().to_ascii_lowercase();
    let svc_suffix = format!(".{OFO_MDNS_SERVICE_TYPE}").to_ascii_lowercase();
    let svc_no_dot = svc_suffix.trim_end_matches('.');
    if let Some(stripped) = s.strip_suffix(&svc_suffix) {
        s = stripped.to_owned();
    } else if let Some(stripped) = s.strip_suffix(svc_no_dot) {
        s = stripped.to_owned();
    } else if let Some(stripped) = s.strip_suffix(".local.") {
        s = stripped.to_owned();
    } else if let Some(stripped) = s.strip_suffix(".local") {
        s = stripped.to_owned();
    }
    s.trim_end_matches('.').trim().to_owned()
}

/// Derives the 8-byte rotating mDNS discovery hint tag:
/// `Trunc_8(BLAKE3_keyed(discovery_key, "ofo-disc-v1\0" || canonical(ephemeral_label)))`.
///
/// The tag is strictly a discovery hint (never authentication; `Noise_IK` still authenticates).
pub fn derive_discovery_tag(
    discovery_key: &[u8; 32],
    ephemeral_label: &str,
) -> [u8; DISCOVERY_TAG_LEN] {
    let normalized = canonicalize_ephemeral_label(ephemeral_label);
    let mut hasher = blake3::Hasher::new_keyed(discovery_key);
    hasher.update(DISCOVERY_TAG_DOMAIN);
    hasher.update(normalized.as_bytes());
    let digest = hasher.finalize();
    let mut tag = [0u8; DISCOVERY_TAG_LEN];
    tag.copy_from_slice(&digest.as_bytes()[..DISCOVERY_TAG_LEN]);
    tag
}

/// Leniently parses a 16-char hex `dt` TXT record value into an 8-byte discovery tag.
/// Returns `None` if absent or malformed so callers never drop the whole mDNS record.
pub fn parse_discovery_tag_hex(raw: &str) -> Option<[u8; DISCOVERY_TAG_LEN]> {
    let trimmed = raw.trim();
    if trimmed.len() != DISCOVERY_TAG_LEN * 2 {
        return None;
    }
    let decoded = HEXLOWER
        .decode(trimmed.to_ascii_lowercase().as_bytes())
        .ok()?;
    <[u8; DISCOVERY_TAG_LEN]>::try_from(decoded.as_slice()).ok()
}

/// Builds the strict minimal privacy-preserving TXT records (`v`, `roles`, `pair`).
pub fn build_txt_properties(
    mode: NodeMode,
    pairing_open: bool,
) -> Vec<(&'static str, &'static str)> {
    let roles = match mode {
        NodeMode::Dual => "dual",
        NodeMode::Target => "target",
        NodeMode::Controller => "controller",
    };
    let pair = if pairing_open { "1" } else { "0" };
    vec![("v", "1"), ("roles", roles), ("pair", pair)]
}

/// Builds mDNS TXT records including the optional rotating 8-byte `dt` discovery tag.
pub fn build_txt_properties_with_tag(
    mode: NodeMode,
    pairing_open: bool,
    discovery_tag: Option<[u8; DISCOVERY_TAG_LEN]>,
) -> Vec<(&'static str, String)> {
    let mut props: Vec<(&'static str, String)> = build_txt_properties(mode, pairing_open)
        .into_iter()
        .map(|(k, v)| (k, v.to_owned()))
        .collect();
    if let Some(tag) = discovery_tag {
        props.push((DISCOVERY_TAG_TXT_KEY, HEXLOWER.encode(&tag)));
    }
    props
}

#[derive(Clone)]
struct AdvertiserState {
    visibility: Visibility,
    pairing_open: bool,
    active_identity: Option<EphemeralMdnsIdentity>,
    active_fullname: Option<String>,
    discovery_key: Option<Zeroizing<[u8; 32]>>,
}

/// Privacy-first Target mDNS responder for `_ofo._tcp.local.`.
///
/// Enforces role gating (`controller`-only Nodes are denied), zero broadcast when
/// [`Visibility::Hidden`], and fresh ephemeral label/hostname rotation when returning to
/// [`Visibility::Discoverable`].
pub struct MdnsAdvertiser {
    daemon: Option<ServiceDaemon>,
    port: u16,
    mode: NodeMode,
    state: Mutex<AdvertiserState>,
}

impl std::fmt::Debug for MdnsAdvertiser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let guard = self.state.lock().expect("advertiser mutex poisoned");
        f.debug_struct("MdnsAdvertiser")
            .field("port", &self.port)
            .field("mode", &self.mode)
            .field("visibility", &guard.visibility)
            .field("pairing_open", &guard.pairing_open)
            .field("advertising", &guard.active_identity.is_some())
            .finish()
    }
}

impl MdnsAdvertiser {
    /// Starts an mDNS advertiser backed by `mdns_sd::ServiceDaemon` according to `initial_visibility`.
    pub fn new(
        node: &OfoNode,
        port: u16,
        initial_visibility: Visibility,
    ) -> Result<Self, TransportError> {
        if !node.can_emit_discovery() {
            return Err(TransportError::RoleDenied(
                "This node is running in controller-only mode and must not emit mDNS discovery."
                    .into(),
            ));
        }
        let daemon = ServiceDaemon::new().map_err(|e| {
            TransportError::Io(io::Error::other(format!(
                "mDNS daemon failed to start: {e}"
            )))
        })?;
        let discovery_key = node.target_db().and_then(|tdb| tdb.discovery_key().ok());
        Self::with_daemon(
            Some(daemon),
            node.mode(),
            port,
            initial_visibility,
            discovery_key,
        )
    }

    /// Constructs an advertiser without spawning a multicast socket daemon (useful in restricted
    /// sandboxes or deterministic state-machine tests).
    pub fn new_without_daemon(
        node: &OfoNode,
        port: u16,
        initial_visibility: Visibility,
    ) -> Result<Self, TransportError> {
        if !node.can_emit_discovery() {
            return Err(TransportError::RoleDenied(
                "This node is running in controller-only mode and must not emit mDNS discovery."
                    .into(),
            ));
        }
        let discovery_key = node.target_db().and_then(|tdb| tdb.discovery_key().ok());
        Self::with_daemon(None, node.mode(), port, initial_visibility, discovery_key)
    }

    fn with_daemon(
        daemon: Option<ServiceDaemon>,
        mode: NodeMode,
        port: u16,
        initial_visibility: Visibility,
        discovery_key: Option<Zeroizing<[u8; 32]>>,
    ) -> Result<Self, TransportError> {
        let advertiser = Self {
            daemon,
            port,
            mode,
            state: Mutex::new(AdvertiserState {
                visibility: Visibility::Hidden,
                pairing_open: false,
                active_identity: None,
                active_fullname: None,
                discovery_key,
            }),
        };
        if initial_visibility == Visibility::Discoverable {
            advertiser.set_visibility(Visibility::Discoverable)?;
        }
        Ok(advertiser)
    }

    fn register_identity(
        &self,
        id: &EphemeralMdnsIdentity,
        pairing_open: bool,
        discovery_key: Option<&Zeroizing<[u8; 32]>>,
    ) -> Result<(), TransportError> {
        let Some(daemon) = &self.daemon else {
            return Ok(());
        };
        let tag = discovery_key.map(|k| derive_discovery_tag(k, &id.instance_label));
        let owned_props = build_txt_properties_with_tag(self.mode, pairing_open, tag);
        let props: Vec<(&str, &str)> = owned_props.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let info = ServiceInfo::new(
            OFO_MDNS_SERVICE_TYPE,
            &id.instance_label,
            &id.srv_hostname,
            "",
            self.port,
            props.as_slice(),
        )
        .map_err(|e| {
            TransportError::Io(io::Error::new(io::ErrorKind::InvalidInput, e.to_string()))
        })?
        .enable_addr_auto();
        daemon.register(info).map_err(|e| {
            TransportError::Io(io::Error::other(format!("mDNS register failed: {e}")))
        })?;
        Ok(())
    }

    /// Toggles advertisement visibility.
    ///
    /// Switching to [`Visibility::Hidden`] unregisters all active mDNS records; switching back to
    /// [`Visibility::Discoverable`] rotates to a fresh [`EphemeralMdnsIdentity`].
    pub fn set_visibility(&self, vis: Visibility) -> Result<(), TransportError> {
        let mut guard = self.state.lock().expect("advertiser mutex poisoned");
        match vis {
            Visibility::Hidden => {
                if let Some(fullname) = guard.active_fullname.take()
                    && let Some(daemon) = &self.daemon
                {
                    let _ = daemon.unregister(&fullname);
                }
                guard.active_identity = None;
                guard.visibility = Visibility::Hidden;
                Ok(())
            }
            Visibility::Discoverable => {
                if guard.visibility == Visibility::Discoverable && guard.active_identity.is_some() {
                    return Ok(());
                }
                let id = EphemeralMdnsIdentity::generate()?;
                let fullname = id.fullname();
                self.register_identity(&id, guard.pairing_open, guard.discovery_key.as_ref())?;
                guard.active_fullname = Some(fullname);
                guard.active_identity = Some(id);
                guard.visibility = Visibility::Discoverable;
                Ok(())
            }
        }
    }

    /// Updates the `pair=0|1` TXT flag on the active advertisement (when Discoverable).
    pub fn set_pairing_open(&self, open: bool) -> Result<(), TransportError> {
        let mut guard = self.state.lock().expect("advertiser mutex poisoned");
        if guard.pairing_open == open {
            return Ok(());
        }
        guard.pairing_open = open;
        if guard.visibility == Visibility::Discoverable
            && let Some(id) = guard.active_identity.as_ref()
        {
            self.register_identity(id, open, guard.discovery_key.as_ref())?;
        }
        Ok(())
    }

    /// Replaces the Target `discovery_key` and, when actively advertising, unregisters the old
    /// instance and immediately republishes under a fresh `ephemeral_label` and `dt` tag so a
    /// revoked Controller (or passive observer) cannot link the rotation across advertisements.
    pub fn rotate_identity(&self, new_key: Zeroizing<[u8; 32]>) -> Result<(), TransportError> {
        let mut guard = self.state.lock().expect("advertiser mutex poisoned");
        guard.discovery_key = Some(new_key);
        if guard.visibility == Visibility::Discoverable {
            if let Some(old_fullname) = guard.active_fullname.take()
                && let Some(daemon) = &self.daemon
            {
                let _ = daemon.unregister(&old_fullname);
            }
            let id = EphemeralMdnsIdentity::generate()?;
            let fullname = id.fullname();
            self.register_identity(&id, guard.pairing_open, guard.discovery_key.as_ref())?;
            guard.active_fullname = Some(fullname);
            guard.active_identity = Some(id);
        }
        Ok(())
    }

    pub fn is_advertising(&self) -> bool {
        self.state
            .lock()
            .expect("advertiser mutex poisoned")
            .active_identity
            .is_some()
    }

    pub fn advertised_hostname(&self) -> Option<String> {
        self.state
            .lock()
            .expect("advertiser mutex poisoned")
            .active_identity
            .as_ref()
            .map(|id| id.srv_hostname.clone())
    }

    pub fn advertised_instance(&self) -> Option<String> {
        self.state
            .lock()
            .expect("advertiser mutex poisoned")
            .active_identity
            .as_ref()
            .map(|id| id.instance_label.clone())
    }

    pub fn visibility(&self) -> Visibility {
        self.state
            .lock()
            .expect("advertiser mutex poisoned")
            .visibility
    }

    pub fn pairing_open(&self) -> bool {
        self.state
            .lock()
            .expect("advertiser mutex poisoned")
            .pairing_open
    }

    pub const fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for MdnsAdvertiser {
    fn drop(&mut self) {
        let fullname = self
            .state
            .lock()
            .ok()
            .and_then(|mut guard| guard.active_fullname.take());
        if let Some(daemon) = self.daemon.take() {
            if let Some(name) = fullname {
                let _ = daemon.unregister(&name);
            }
            let _ = daemon.shutdown();
        }
    }
}

/// Candidate endpoint learned from `_ofo._tcp.local.` mDNS discovery (untrusted until `Noise_IK`
/// authenticates the Target's static key).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredEndpoint {
    pub addr: SocketAddr,
    pub ephemeral_label: String,
    pub pairing_open: bool,
    /// Optional 8-byte rotating discovery hint parsed from mDNS TXT `dt` (never authentication).
    pub discovery_tag: Option<[u8; DISCOVERY_TAG_LEN]>,
}

/// Sleep-counting negative cache keyed by `(ip, port, ephemeral_label)`.
///
/// Prevents repeatedly hammering an unresponsive or imposter mDNS endpoint for a given peer
/// during its `60 s` TTL, while immediately bypassing the entry if the remote Peer rotates its
/// IP, port, or ephemeral label. Scoped by `peer_node_id` so probing Peer Y while searching for
/// Peer X never poisons Peer Y's own endpoint.
type NegativeCacheKey = ([u8; 32], IpAddr, u16, String);

pub struct NegativeEndpointCache {
    clock: Arc<dyn ClockSource>,
    ttl_ms: u64,
    max_entries: usize,
    entries: Mutex<HashMap<NegativeCacheKey, u64>>,
}

impl std::fmt::Debug for NegativeEndpointCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let len = self.entries.lock().map(|g| g.len()).unwrap_or(0);
        f.debug_struct("NegativeEndpointCache")
            .field("ttl_ms", &self.ttl_ms)
            .field("max_entries", &self.max_entries)
            .field("entries", &len)
            .finish()
    }
}

impl Default for NegativeEndpointCache {
    fn default() -> Self {
        Self::new(Arc::new(BoottimeClockSource), DEFAULT_NEGATIVE_CACHE_TTL_MS)
    }
}

impl NegativeEndpointCache {
    /// Creates a new sleep-counting negative endpoint cache with the given `clock` and `ttl_ms`.
    pub fn new(clock: Arc<dyn ClockSource>, ttl_ms: u64) -> Self {
        Self {
            clock,
            ttl_ms: ttl_ms.max(1),
            max_entries: DEFAULT_NEGATIVE_CACHE_MAX_ENTRIES,
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// Overrides the maximum capacity (defaults to `1_024` entries).
    pub fn with_max_entries(mut self, max_entries: usize) -> Self {
        self.max_entries = max_entries.max(1);
        self
    }

    /// Records a failed/dropped handshake for `(peer_node_id, ip, port, ephemeral_label)` at `clock.now_ms()`.
    pub fn record_failure(
        &self,
        peer_node_id: &[u8; 32],
        ip: IpAddr,
        port: u16,
        ephemeral_label: &str,
    ) {
        let now = self.clock.now_ms();
        let mut map = self.entries.lock().expect("negative cache mutex poisoned");
        let ttl = self.ttl_ms;
        map.retain(|_, &mut recorded_at| now.saturating_sub(recorded_at) < ttl);

        let key = (*peer_node_id, ip, port, ephemeral_label.to_owned());
        if map.len() >= self.max_entries
            && !map.contains_key(&key)
            && let Some(oldest_key) = map.iter().min_by_key(|(_, ts)| *ts).map(|(k, _)| k.clone())
        {
            map.remove(&oldest_key);
        }
        map.insert(key, now);
    }

    /// Returns `true` if `(peer_node_id, ip, port, ephemeral_label)` has an unexpired negative entry.
    pub fn is_blocked(
        &self,
        peer_node_id: &[u8; 32],
        ip: IpAddr,
        port: u16,
        ephemeral_label: &str,
    ) -> bool {
        let now = self.clock.now_ms();
        let key = (*peer_node_id, ip, port, ephemeral_label.to_owned());
        let mut map = self.entries.lock().expect("negative cache mutex poisoned");
        let Some(&recorded_at) = map.get(&key) else {
            return false;
        };
        if now.saturating_sub(recorded_at) >= self.ttl_ms {
            map.remove(&key);
            return false;
        }
        true
    }

    /// Returns the count of currently active (unexpired) entries.
    pub fn len(&self) -> usize {
        let now = self.clock.now_ms();
        let ttl = self.ttl_ms;
        let mut map = self.entries.lock().expect("negative cache mutex poisoned");
        map.retain(|_, &mut recorded_at| now.saturating_sub(recorded_at) < ttl);
        map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn clear(&self) {
        self.entries
            .lock()
            .expect("negative cache mutex poisoned")
            .clear();
    }
}

/// Service names one advertised address may hold in the warm cache.
pub const MAX_WARM_SERVICES_PER_IP: usize = 4;

/// Makes room for a new service name so one address cannot crowd out the rest.
fn make_room(map: &mut HashMap<String, Vec<DiscoveredEndpoint>>, key: &str, ip: IpAddr) {
    if map.contains_key(key) {
        return;
    }
    let mut held: HashMap<IpAddr, Vec<&String>> = HashMap::new();
    for (name, list) in map.iter() {
        if let Some(first) = list.first() {
            held.entry(first.addr.ip()).or_default().push(name);
        }
    }
    let victim = match held.get(&ip) {
        Some(names) if names.len() >= MAX_WARM_SERVICES_PER_IP => names.first(),
        _ if map.len() >= MAX_WARM_DISCOVERY_SERVICES => held
            .values()
            .max_by_key(|names| names.len())
            .and_then(|names| names.first()),
        _ => None,
    }
    .map(|name| (*name).clone());
    if let Some(name) = victim {
        map.remove(&name);
    }
}

/// Thread-safe cache of active warm mDNS candidates learned via [`MdnsBrowser`] or test injection.
#[derive(Debug, Default)]
pub struct WarmDiscoveryCache {
    by_fullname: Mutex<HashMap<String, Vec<DiscoveredEndpoint>>>,
}

impl WarmDiscoveryCache {
    pub fn new() -> Self {
        Self::default()
    }

    fn normalize_fullname(name: &str) -> String {
        name.trim().to_ascii_lowercase()
    }

    fn key_for_label(label: &str) -> String {
        let suffix = format!(".{OFO_MDNS_SERVICE_TYPE}").to_ascii_lowercase();
        let lower = label.trim().to_ascii_lowercase();
        if lower.ends_with(&suffix) {
            lower
        } else {
            format!("{lower}{suffix}")
        }
    }

    /// Inserts or updates a single warm candidate (used by tests and manual/out-of-band hints).
    pub fn upsert_candidate(&self, endpoint: DiscoveredEndpoint) {
        if !is_local_or_private_ip(endpoint.addr.ip()) {
            return;
        }
        let key = Self::key_for_label(&endpoint.ephemeral_label);
        let mut map = self.by_fullname.lock().expect("warm cache mutex poisoned");
        make_room(&mut map, &key, endpoint.addr.ip());
        let list = map.entry(key).or_default();
        if let Some(existing) = list.iter_mut().find(|e| e.addr == endpoint.addr) {
            *existing = endpoint;
        } else {
            list.push(endpoint);
        }
    }

    /// Replaces the resolved endpoints associated with a specific mDNS service `fullname`.
    pub fn upsert_service_endpoints(&self, fullname: &str, endpoints: Vec<DiscoveredEndpoint>) {
        let key = Self::normalize_fullname(fullname);
        let mut map = self.by_fullname.lock().expect("warm cache mutex poisoned");
        if endpoints.is_empty() {
            map.remove(&key);
        } else {
            make_room(&mut map, &key, endpoints[0].addr.ip());
            map.insert(key, endpoints);
        }
    }

    /// Removes all candidates associated with `fullname`.
    pub fn remove_by_fullname(&self, fullname: &str) {
        let key = Self::normalize_fullname(fullname);
        self.by_fullname
            .lock()
            .expect("warm cache mutex poisoned")
            .remove(&key);
    }

    /// Returns a deduplicated snapshot of warm candidates (IPv4 prioritized before IPv6).
    pub fn candidates(&self) -> Vec<DiscoveredEndpoint> {
        let map = self.by_fullname.lock().expect("warm cache mutex poisoned");
        let mut all: Vec<DiscoveredEndpoint> = map.values().flatten().cloned().collect();
        all.sort_by(|a, b| {
            a.addr
                .is_ipv6()
                .cmp(&b.addr.is_ipv6())
                .then_with(|| a.addr.to_string().cmp(&b.addr.to_string()))
                .then_with(|| a.ephemeral_label.cmp(&b.ephemeral_label))
        });
        let mut seen = HashSet::new();
        all.retain(|ep| seen.insert((ep.addr, ep.ephemeral_label.clone())));
        all
    }

    pub fn clear(&self) {
        self.by_fullname
            .lock()
            .expect("warm cache mutex poisoned")
            .clear();
    }
}

fn endpoints_from_service_info(info: &ServiceInfo) -> Option<(String, Vec<DiscoveredEndpoint>)> {
    if info.get_property_val_str("v") != Some("1") {
        return None;
    }
    match info.get_property_val_str("roles") {
        Some("target" | "dual") => {}
        _ => return None,
    }
    let port = info.get_port();
    if port == 0 {
        return None;
    }
    let fullname = info.get_fullname().to_string();
    let suffix = format!(".{OFO_MDNS_SERVICE_TYPE}").to_ascii_lowercase();
    let lower_full = fullname.to_ascii_lowercase();
    let ephemeral_label = if lower_full.ends_with(&suffix) {
        fullname[..fullname.len().saturating_sub(suffix.len())].to_string()
    } else {
        fullname.clone()
    };
    if ephemeral_label.is_empty() {
        return None;
    }
    let pairing_open = info.get_property_val_str("pair") == Some("1");
    let discovery_tag = info
        .get_property_val_str(DISCOVERY_TAG_TXT_KEY)
        .and_then(parse_discovery_tag_hex);

    let mut ips: Vec<IpAddr> = info
        .get_addresses()
        .iter()
        .copied()
        .filter(|ip| is_local_or_private_ip(*ip))
        .collect();
    ips.sort_by(|a, b| {
        a.is_ipv6()
            .cmp(&b.is_ipv6())
            .then_with(|| a.to_string().cmp(&b.to_string()))
    });

    let endpoints = ips
        .into_iter()
        .map(|ip| DiscoveredEndpoint {
            addr: SocketAddr::new(ip, port),
            ephemeral_label: ephemeral_label.clone(),
            pairing_open,
            discovery_tag,
        })
        .collect();
    Some((fullname, endpoints))
}

/// Controller-side mDNS browser populating a [`WarmDiscoveryCache`] in the background.
pub struct MdnsBrowser {
    daemon: Option<ServiceDaemon>,
    cache: Arc<WarmDiscoveryCache>,
    local_stop_tx: watch::Sender<bool>,
    task: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for MdnsBrowser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MdnsBrowser")
            .field("active", &self.task.is_some())
            .finish_non_exhaustive()
    }
}

impl MdnsBrowser {
    /// Starts browsing for [`OFO_MDNS_SERVICE_TYPE`] on a background tokio task until `shutdown`
    /// signals `true` or this [`MdnsBrowser`] is dropped.
    ///
    /// Enforces `node.mode().has_controller()` (`target`-only Nodes do not browse as Controllers).
    pub fn start(
        node: &OfoNode,
        cache: Arc<WarmDiscoveryCache>,
        mut shutdown: watch::Receiver<bool>,
    ) -> Result<Self, TransportError> {
        if !node.mode().has_controller() {
            return Err(TransportError::RoleDenied(
                "This node is running in target-only mode and cannot browse as a Controller."
                    .into(),
            ));
        }
        let daemon = ServiceDaemon::new().map_err(|e| {
            TransportError::Io(io::Error::other(format!(
                "mDNS daemon failed to start: {e}"
            )))
        })?;
        let receiver = daemon.browse(OFO_MDNS_SERVICE_TYPE).map_err(|e| {
            let _ = daemon.shutdown();
            TransportError::Io(io::Error::other(format!("mDNS browse failed: {e}")))
        })?;

        let (local_stop_tx, mut local_stop_rx) = watch::channel(false);
        let cache_clone = Arc::clone(&cache);
        let task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    changed = shutdown.changed() => {
                        if changed.is_err() || *shutdown.borrow() {
                            break;
                        }
                    }
                    changed = local_stop_rx.changed() => {
                        if changed.is_err() || *local_stop_rx.borrow() {
                            break;
                        }
                    }
                    evt = receiver.recv_async() => {
                        match evt {
                            Ok(ServiceEvent::ServiceResolved(info)) => {
                                if let Some((fullname, endpoints)) = endpoints_from_service_info(&info) {
                                    cache_clone.upsert_service_endpoints(&fullname, endpoints);
                                }
                            }
                            Ok(ServiceEvent::ServiceRemoved(_, fullname)) => {
                                cache_clone.remove_by_fullname(&fullname);
                            }
                            Ok(_) => {}
                            Err(_) => break,
                        }
                    }
                }
            }
        });

        Ok(Self {
            daemon: Some(daemon),
            cache,
            local_stop_tx,
            task: Some(task),
        })
    }

    pub fn cache(&self) -> &Arc<WarmDiscoveryCache> {
        &self.cache
    }
}

impl Drop for MdnsBrowser {
    fn drop(&mut self) {
        let _ = self.local_stop_tx.send(true);
        if let Some(task) = self.task.take() {
            task.abort();
        }
        if let Some(daemon) = self.daemon.take() {
            let _ = daemon.stop_browse(OFO_MDNS_SERVICE_TYPE);
            let _ = daemon.shutdown();
        }
    }
}

/// Tuning parameters for Happy-Eyeballs LAN reconnection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HappyEyeballsConfig {
    /// Head start given to the primary cached authenticated IP before probing mDNS candidates.
    pub cached_head_start_ms: u64,
    /// Maximum concurrent `Noise_IK` probes across warm mDNS candidates.
    pub max_concurrent_probes: usize,
    /// Per-probe handshake timeout for warm mDNS candidates.
    pub probe_timeout_ms: u64,
    /// Total time budget for the reconnection attempt.
    pub total_budget_ms: u64,
}

impl Default for HappyEyeballsConfig {
    fn default() -> Self {
        Self {
            cached_head_start_ms: DEFAULT_HAPPY_EYEBALLS_HEAD_START_MS,
            max_concurrent_probes: DEFAULT_HAPPY_EYEBALLS_MAX_PROBES,
            probe_timeout_ms: DEFAULT_HAPPY_EYEBALLS_PROBE_TIMEOUT_MS,
            total_budget_ms: DEFAULT_HAPPY_EYEBALLS_TOTAL_BUDGET_MS,
        }
    }
}

async fn run_warm_probe(
    node: &OfoNode,
    peer_node_id: &[u8; 32],
    candidate: DiscoveredEndpoint,
    probe_timeout: Duration,
) -> (DiscoveredEndpoint, Result<IkSession, TransportError>) {
    let addr = candidate.addr;
    let res = match timeout(probe_timeout, connect_ik(node, peer_node_id, addr)).await {
        Ok(inner) => inner,
        Err(_) => Err(TransportError::HandshakeDroppedOrTimeout { addr }),
    };
    (candidate, res)
}

/// Connects to `peer_node_id` using cached-IP head start + parallel Happy-Eyeballs fallback across
/// warm mDNS candidates, never aborting an in-flight cached IP attempt when head start expires.
///
/// Security invariants:
/// - Requires `controller.db` (`target`-only Nodes cannot initiate Controller connections).
/// - Never evicts or overwrites `peer_endpoints` in `controller.db` on failure.
/// - Records unmatched/dropped warm mDNS probes in `negative_cache`.
/// - Returns only after `Noise_IK` Msg 2 cryptographically authenticates `peer_node_id`.
pub async fn connect_ik_happy_eyeballs(
    node: &OfoNode,
    peer_node_id: &[u8; 32],
    warm_cache: &WarmDiscoveryCache,
    negative_cache: &NegativeEndpointCache,
    config: HappyEyeballsConfig,
) -> Result<IkSession, TransportError> {
    let Some(cdb) = node.controller_db() else {
        return Err(TransportError::RoleDenied(
            "This node is running in target-only mode and cannot open Controller sessions.".into(),
        ));
    };

    let Some(peer) = cdb.get_peer(peer_node_id)? else {
        return Err(TransportError::PeerUnknownOrRevoked("unknown peer".into()));
    };
    if peer.revoked {
        return Err(TransportError::PeerUnknownOrRevoked(peer.display_id));
    }
    let (derived_id, _) = derive_node_id(&peer.static_pubkey);
    if derived_id != *peer_node_id {
        return Err(TransportError::PeerUnknownOrRevoked(
            "stored static public key does not match peer node_id".into(),
        ));
    }

    let peer_discovery_key = cdb.get_peer_discovery_key(peer_node_id)?;
    let self_discovery_key = node.target_db().and_then(|tdb| tdb.discovery_key().ok());
    let is_self_endpoint = |cand: &DiscoveredEndpoint| -> bool {
        match (&self_discovery_key, cand.discovery_tag) {
            (Some(key), Some(actual_tag)) => {
                let expected = derive_discovery_tag(key, &cand.ephemeral_label);
                bool::from(actual_tag.ct_eq(&expected))
            }
            _ => false,
        }
    };
    let warm_candidates: Vec<DiscoveredEndpoint> = warm_cache
        .candidates()
        .into_iter()
        .filter(|cand| !is_self_endpoint(cand))
        .collect();
    let tag_matches_key = |cand: &DiscoveredEndpoint| -> bool {
        match (&peer_discovery_key, cand.discovery_tag) {
            (Some(key), Some(actual_tag)) => {
                let expected = derive_discovery_tag(key, &cand.ephemeral_label);
                bool::from(actual_tag.ct_eq(&expected))
            }
            _ => false,
        }
    };
    let cached_addrs: Vec<SocketAddr> = cdb
        .list_endpoints(peer_node_id)?
        .into_iter()
        .filter_map(|ep| ep.addr.parse::<SocketAddr>().ok())
        .collect();
    let db_primary_cached = cached_addrs.first().copied();
    let first_tag_match_addr = warm_candidates
        .iter()
        .find(|cand| {
            !negative_cache.is_blocked(
                peer_node_id,
                cand.addr.ip(),
                cand.addr.port(),
                &cand.ephemeral_label,
            ) && tag_matches_key(cand)
        })
        .map(|cand| cand.addr);
    let primary_has_mismatched_tag = db_primary_cached.is_some_and(|p| {
        peer_discovery_key.is_some()
            && warm_candidates.iter().any(|cand| {
                cand.addr == p && cand.discovery_tag.is_some() && !tag_matches_key(cand)
            })
    });
    // Prefer a tag-matching warm candidate ahead of a stale cached IP (DHCP reuse) so we
    // avoid even a single bystander `NoiseDecrypt` probe.
    let primary_cached = match (db_primary_cached, first_tag_match_addr) {
        (Some(p), Some(tm))
            if tm != p && (primary_has_mismatched_tag || peer_discovery_key.is_some()) =>
        {
            Some(tm)
        }
        (Some(_), None) if primary_has_mismatched_tag => None,
        (p, tm) => p.or(tm),
    };

    let total_budget = Duration::from_millis(config.total_budget_ms.max(1));
    let overall_deadline = TokioInstant::now() + total_budget;

    let mut cached_active = primary_cached.is_some();
    let mut cached_fut = Box::pin(async move {
        match primary_cached {
            Some(addr) => connect_ik(node, peer_node_id, addr).await,
            None => Err(TransportError::Io(io::Error::new(
                io::ErrorKind::NotFound,
                "no cached endpoint",
            ))),
        }
    });
    let mut last_err: Option<TransportError> = None;

    if let Some(_primary_addr) = primary_cached {
        let head_start = Duration::from_millis(
            config
                .cached_head_start_ms
                .min(config.total_budget_ms)
                .max(1),
        );
        tokio::select! {
            res = &mut cached_fut => {
                match res {
                    Ok(session) => return Ok(session),
                    Err(err) => {
                        cached_active = false;
                        last_err = Some(err);
                    }
                }
            }
            _ = sleep(head_start) => {
                // Head start elapsed: intentionally keep `cached_fut` running (`cached_active = true`)
                // so a Target waking from Wi-Fi power-save can still win the race.
            }
        }
    }

    let mut seen_addrs = HashSet::new();
    if let Some(primary) = primary_cached {
        seen_addrs.insert(primary);
    }

    let mut remaining_warm: VecDeque<DiscoveredEndpoint> = VecDeque::new();
    let mut tag_matches: VecDeque<DiscoveredEndpoint> = VecDeque::new();
    let mut fallback_warm: VecDeque<DiscoveredEndpoint> = VecDeque::new();
    for addr in cached_addrs {
        if seen_addrs.insert(addr) {
            remaining_warm.push_back(DiscoveredEndpoint {
                addr,
                ephemeral_label: String::new(),
                pairing_open: false,
                discovery_tag: None,
            });
        }
    }
    for cand in warm_candidates {
        if !seen_addrs.insert(cand.addr) {
            continue;
        }
        if negative_cache.is_blocked(
            peer_node_id,
            cand.addr.ip(),
            cand.addr.port(),
            &cand.ephemeral_label,
        ) {
            continue;
        }
        if tag_matches_key(&cand) {
            tag_matches.push_back(cand);
        } else {
            fallback_warm.push_back(cand);
        }
    }
    // Prefer tag-matching warm candidates first to avoid probing bystanders; fall back to
    // non-matching candidates only if no cached or tag-matching candidate exists/succeeds
    // (handles stale `discovery_key` after another Controller is revoked).
    remaining_warm.extend(tag_matches);
    remaining_warm.extend(fallback_warm);

    if !cached_active && remaining_warm.is_empty() {
        return Err(last_err.unwrap_or_else(|| {
            TransportError::Io(io::Error::new(
                io::ErrorKind::NotFound,
                "No reachable LAN endpoint found for this peer.",
            ))
        }));
    }

    let max_probes = config.max_concurrent_probes.max(1);
    let probe_timeout = Duration::from_millis(config.probe_timeout_ms.max(1));
    let mut warm_probes = FuturesUnordered::new();

    for _ in 0..max_probes {
        if let Some(cand) = remaining_warm.pop_front() {
            warm_probes.push(run_warm_probe(node, peer_node_id, cand, probe_timeout));
        } else {
            break;
        }
    }

    loop {
        if !cached_active && warm_probes.is_empty() {
            break;
        }

        tokio::select! {
            _ = sleep_until(overall_deadline) => {
                if last_err.is_none()
                    && let Some(addr) = primary_cached
                {
                    last_err = Some(TransportError::HandshakeDroppedOrTimeout { addr });
                }
                break;
            }
            res = &mut cached_fut, if cached_active => {
                match res {
                    Ok(session) => return Ok(session),
                    Err(err) => {
                        cached_active = false;
                        last_err = Some(err);
                    }
                }
            }
            Some((cand, res)) = warm_probes.next(), if !warm_probes.is_empty() => {
                match res {
                    Ok(session) => return Ok(session),
                    Err(err) => {
                        if !cand.ephemeral_label.is_empty()
                            && matches!(
                                err,
                                TransportError::HandshakeDroppedOrTimeout { .. }
                                    | TransportError::ConnectionRefused { .. }
                            )
                        {
                            negative_cache.record_failure(
                                peer_node_id,
                                cand.addr.ip(),
                                cand.addr.port(),
                                &cand.ephemeral_label,
                            );
                        }
                        last_err = Some(err);
                        if let Some(next_cand) = remaining_warm.pop_front() {
                            warm_probes.push(run_warm_probe(
                                node,
                                peer_node_id,
                                next_cand,
                                probe_timeout,
                            ));
                        }
                    }
                }
            }
        }
    }

    Err(last_err.unwrap_or_else(|| {
        TransportError::Io(io::Error::new(
            io::ErrorKind::TimedOut,
            "Timed out waiting for a LAN connection to this peer.",
        ))
    }))
}

/// Opens a [`ControllerSession`] using Happy-Eyeballs LAN reconnection and completes `Hello` +
/// conditional `CapabilityList` manifest sync.
#[allow(clippy::too_many_arguments)]
pub async fn open_session_happy_eyeballs(
    node: &OfoNode,
    peer_node_id: &[u8; 32],
    warm_cache: &WarmDiscoveryCache,
    negative_cache: &NegativeEndpointCache,
    happy_config: HappyEyeballsConfig,
    cached_manifest_hash: Option<[u8; 32]>,
    session_config: ControllerSessionConfig,
    clock: Arc<dyn ClockSource>,
) -> Result<(ControllerSession, Option<pb::CapabilityList>), TransportError> {
    let ik =
        connect_ik_happy_eyeballs(node, peer_node_id, warm_cache, negative_cache, happy_config)
            .await?;
    ControllerSession::open_over_ik(node, ik, cached_manifest_hash, session_config, clock).await
}
