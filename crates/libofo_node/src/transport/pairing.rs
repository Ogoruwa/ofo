//! Single-flight, single-shot, mode-locked 90 s Pairing Mode:
//! - `short_code`: `Noise_XX_25519_ChaChaPoly_BLAKE3` + encrypted commit-then-reveal 6-digit SAS
//! - `qr`: `Noise_XXpsk3_25519_ChaChaPoly_BLAKE3` with pre-Msg-3 static key verification & zero downgrade

use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use data_encoding::BASE64URL_NOPAD;
use futures_util::{SinkExt, StreamExt};
use ofo_proto::{
    HandshakePattern, Preamble, derive_node_id, derive_sas_code, derive_sas_commit, pb,
    verify_sas_commit, wire_length_codec,
};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio::sync::{oneshot, watch};
use tokio::time::timeout;
use tokio_util::codec::Framed;
use zeroize::{Zeroize, Zeroizing};

use crate::clock::{BoottimeClockSource, ClockSource, PAIRING_WINDOW_TTL_MS, boottime_now_ms};
use crate::db::{PairedControllerRecord, PeerRecord};
use crate::error::NodeError;
use crate::runtime::{BoxFuture, OfoNode, PairingHandler, PairingSessionInfo, PendingSasInfo};
use crate::transport::config::HANDSHAKE_TIMEOUT_MS;
use crate::transport::error::{TransportError, classify_connect_io_error};
use crate::transport::ik::upgrade_to_noise_framed;

const MAX_PAIRING_HANDSHAKE_PKT_LEN: usize = 128;
const MAX_PAIRING_WINDOW_SECS: u32 = 90;

/// Result of a completed pairing ceremony.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingOutcome {
    pub peer_node_id: [u8; 32],
    pub peer_display_id: String,
    pub peer_static_pubkey: [u8; 32],
    pub remote_addr: SocketAddr,
}

/// QR code payload displayed by a Target in `qr` (`Noise_XXpsk3`) Pairing Mode.
///
/// The 256-bit one-time PSK is held in [`Zeroizing`] so it is wiped from RAM on drop.
#[derive(Clone)]
pub struct QrPairingPayload {
    pub node_id: [u8; 32],
    pub static_pubkey: [u8; 32],
    pub lan_addrs: Vec<SocketAddr>,
    pub psk: Zeroizing<[u8; 32]>,
}

impl std::fmt::Debug for QrPairingPayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QrPairingPayload")
            .field("node_id", &self.node_id)
            .field("static_pubkey", &self.static_pubkey)
            .field("lan_addrs", &self.lan_addrs)
            .finish_non_exhaustive()
    }
}

const QR_COMPACT_SCHEME: &str = "ofo";
const QR_COMPACT_VERSION: &str = "1";
const QR_COMPACT_PREFIX: &str = "ofo:1:";
const QR_MAX_ADDRS: usize = 8;

impl QrPairingPayload {
    /// Encodes the QR pairing payload as compact binary with `"ofo:<version>:<base64url>"`
    /// format (currently `"ofo:1:<base64url>"`, Base64url without padding).
    /// Layout: `static_pubkey(32) || psk(32) || count(1) || addrs*`.
    /// Each addr is `4 || ipv4(4) || port_be(2)` or `6 || ipv6(16) || port_be(2)`.
    /// `node_id` is omitted because it is deterministically derived from `static_pubkey`.
    pub fn encode_compact(&self) -> Zeroizing<String> {
        let count = self.lan_addrs.len().min(QR_MAX_ADDRS);
        let mut buf = Zeroizing::new(Vec::with_capacity(32 + 32 + 1 + count * 7));
        buf.extend_from_slice(&self.static_pubkey);
        buf.extend_from_slice(&*self.psk);
        buf.push(count as u8);
        for addr in self.lan_addrs.iter().take(count) {
            match addr {
                SocketAddr::V4(v4) => {
                    buf.push(4);
                    buf.extend_from_slice(&v4.ip().octets());
                    buf.extend_from_slice(&v4.port().to_be_bytes());
                }
                SocketAddr::V6(v6) => {
                    buf.push(6);
                    buf.extend_from_slice(&v6.ip().octets());
                    buf.extend_from_slice(&v6.port().to_be_bytes());
                }
            }
        }
        let mut out = Zeroizing::new(String::with_capacity(
            QR_COMPACT_PREFIX.len() + (buf.len() * 4).div_ceil(3),
        ));
        out.push_str(QR_COMPACT_PREFIX);
        out.push_str(&BASE64URL_NOPAD.encode(&buf));
        out
    }

    /// Decodes a compact `"ofo:<version>:<base64url>"` QR pairing payload (currently version `1`).
    pub fn decode_compact(raw: &str) -> Result<Self, TransportError> {
        let trimmed = raw.trim();
        let invalid = |msg: &str| {
            TransportError::Io(io::Error::new(io::ErrorKind::InvalidInput, msg.to_owned()))
        };
        let mut parts = trimmed.splitn(3, ':');
        let (Some(scheme), Some(version), Some(encoded)) =
            (parts.next(), parts.next(), parts.next())
        else {
            return Err(invalid(
                "Invalid QR pairing payload: expected `ofo:<version>:<data>` format.",
            ));
        };
        if scheme != QR_COMPACT_SCHEME {
            return Err(invalid(
                "Invalid QR pairing payload: expected `ofo:` prefix.",
            ));
        }
        if version != QR_COMPACT_VERSION {
            return Err(invalid("Unsupported QR pairing payload version."));
        }
        let bytes = Zeroizing::new(BASE64URL_NOPAD.decode(encoded.as_bytes()).map_err(|e| {
            TransportError::Io(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("Invalid Base64url in QR pairing payload: {e}"),
            ))
        })?);
        if bytes.len() < 32 + 32 + 1 {
            return Err(invalid("QR pairing payload is truncated."));
        }
        let static_pubkey: [u8; 32] = bytes[0..32]
            .try_into()
            .map_err(|_| invalid("QR static_pubkey invalid length."))?;
        let psk_arr: [u8; 32] = bytes[32..64]
            .try_into()
            .map_err(|_| invalid("QR PSK invalid length."))?;
        let count = usize::from(bytes[64]);
        if count > QR_MAX_ADDRS {
            return Err(invalid("QR pairing payload has too many addresses."));
        }

        let mut offset = 65usize;
        let mut lan_addrs = Vec::with_capacity(count);
        for _ in 0..count {
            let Some(&family) = bytes.get(offset) else {
                return Err(invalid("QR pairing payload address entry truncated."));
            };
            offset += 1;
            match family {
                4 => {
                    if offset + 6 > bytes.len() {
                        return Err(invalid("QR IPv4 address entry truncated."));
                    }
                    let ip: [u8; 4] = bytes[offset..offset + 4]
                        .try_into()
                        .map_err(|_| invalid("QR IPv4 invalid."))?;
                    let port = u16::from_be_bytes([bytes[offset + 4], bytes[offset + 5]]);
                    offset += 6;
                    lan_addrs.push(SocketAddr::from((ip, port)));
                }
                6 => {
                    if offset + 18 > bytes.len() {
                        return Err(invalid("QR IPv6 address entry truncated."));
                    }
                    let ip: [u8; 16] = bytes[offset..offset + 16]
                        .try_into()
                        .map_err(|_| invalid("QR IPv6 invalid."))?;
                    let port = u16::from_be_bytes([bytes[offset + 16], bytes[offset + 17]]);
                    offset += 18;
                    lan_addrs.push(SocketAddr::from((ip, port)));
                }
                _ => return Err(invalid("QR address family must be 4 or 6.")),
            }
        }
        if offset != bytes.len() {
            return Err(invalid("QR pairing payload has unexpected trailing bytes."));
        }

        let (node_id, _) = derive_node_id(&static_pubkey);
        Ok(Self {
            node_id,
            static_pubkey,
            lan_addrs,
            psk: Zeroizing::new(psk_arr),
        })
    }
}

/// Callback invoked on the Target *only after* the commit-then-reveal SAS exchange succeeds.
pub trait SasApprovalHook: Send + Sync {
    fn confirm_sas<'a>(
        &'a self,
        peer_display_id: &'a str,
        sas_code: &'a str,
    ) -> BoxFuture<'a, bool>;
}

/// Fail-closed default hook when no interactive Target Admin confirmation callback is attached.
#[derive(Debug, Clone, Copy, Default)]
pub struct RejectSasApproval;

impl SasApprovalHook for RejectSasApproval {
    fn confirm_sas<'a>(
        &'a self,
        _peer_display_id: &'a str,
        _sas_code: &'a str,
    ) -> BoxFuture<'a, bool> {
        Box::pin(async move { false })
    }
}

/// Closure adapter for [`SasApprovalHook`] (used by UI bridges and integration tests).
pub struct FnSasApproval<F>(pub F);

impl<F> SasApprovalHook for FnSasApproval<F>
where
    F: Fn(&str, &str) -> bool + Send + Sync,
{
    fn confirm_sas<'a>(
        &'a self,
        peer_display_id: &'a str,
        sas_code: &'a str,
    ) -> BoxFuture<'a, bool> {
        let approved = (self.0)(peer_display_id, sas_code);
        Box::pin(async move { approved })
    }
}

struct PendingAdminSas {
    info: PendingSasInfo,
    tx: oneshot::Sender<bool>,
}

enum WindowState {
    Closed,
    Armed {
        window_id: u64,
        pattern: HandshakePattern,
        psk: Option<Zeroizing<[u8; 32]>>,
        expires_at_ms: u64,
        claimed: bool,
    },
}

struct CoordinatorInner {
    next_window_id: u64,
    state: WindowState,
    bound_addr: Option<SocketAddr>,
    lan_addrs: Vec<SocketAddr>,
    pending_admin_sas: Option<PendingAdminSas>,
}

/// Target-side single-flight, single-shot, mode-locked Pairing Mode coordinator.
pub struct PairingCoordinator {
    node: Arc<OfoNode>,
    clock: Arc<dyn ClockSource>,
    sas_hook: Option<Arc<dyn SasApprovalHook>>,
    rescanning: AtomicBool,
    inner: Mutex<CoordinatorInner>,
    open_tx: watch::Sender<bool>,
    last_outcome: Mutex<Option<PairingOutcome>>,
}

impl PairingCoordinator {
    /// Creates a new Target [`PairingCoordinator`] waiting for local Target Admin confirmation
    /// (`admin.pair.confirm`) during `short_code` pairing unless a [`SasApprovalHook`] is set.
    pub fn new(node: Arc<OfoNode>) -> Self {
        let (open_tx, _) = watch::channel(false);
        Self {
            node,
            clock: Arc::new(BoottimeClockSource),
            sas_hook: None,
            rescanning: AtomicBool::new(false),
            inner: Mutex::new(CoordinatorInner {
                next_window_id: 1,
                state: WindowState::Closed,
                bound_addr: None,
                lan_addrs: Vec::new(),
                pending_admin_sas: None,
            }),
            open_tx,
            last_outcome: Mutex::new(None),
        }
    }

    pub fn with_clock(mut self, clock: Arc<dyn ClockSource>) -> Self {
        self.clock = clock;
        self
    }

    pub fn with_sas_hook(mut self, hook: Arc<dyn SasApprovalHook>) -> Self {
        self.sas_hook = Some(hook);
        self
    }

    /// Records the listener's bound `SocketAddr` and refreshes the advertised LAN address list.
    pub fn set_bound_addr(&self, addr: SocketAddr) {
        self.inner
            .lock()
            .expect("pairing mutex poisoned")
            .bound_addr = Some(addr);
        let _ = self.refresh_lan_addrs();
    }

    /// Updates the bound LAN `IP:port` list advertised to the local owner when Pairing Mode opens.
    pub fn set_lan_addrs(&self, addrs: Vec<SocketAddr>) {
        self.inner.lock().expect("pairing mutex poisoned").lan_addrs = addrs;
    }

    /// Single-flight rescan of local non-loopback IPv4/IPv6 LAN addresses for `bound_addr`.
    ///
    /// Only one scan runs at a time; concurrent callers receive the current cached snapshot
    /// without starting an overlapping interface enumeration.
    pub fn refresh_lan_addrs(&self) -> Vec<SocketAddr> {
        struct ResetFlag<'a>(&'a AtomicBool);
        impl Drop for ResetFlag<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        if self
            .rescanning
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return self
                .inner
                .lock()
                .expect("pairing mutex poisoned")
                .lan_addrs
                .clone();
        }
        let _reset = ResetFlag(&self.rescanning);
        let bound_addr = self
            .inner
            .lock()
            .expect("pairing mutex poisoned")
            .bound_addr;
        let Some(bound) = bound_addr else {
            return self
                .inner
                .lock()
                .expect("pairing mutex poisoned")
                .lan_addrs
                .clone();
        };
        let addrs = crate::transport::discovery::resolve_advertisable_lan_addrs(bound);
        let mut guard = self.inner.lock().expect("pairing mutex poisoned");
        guard.lan_addrs = addrs.clone();
        addrs
    }

    /// Returns `true` if Pairing Mode is currently armed and unexpired (used for mDNS `pair=0|1`).
    pub fn is_pairing_open(&self) -> bool {
        let now = self.clock.now_ms();
        let mut guard = self.inner.lock().expect("pairing mutex poisoned");
        match &guard.state {
            WindowState::Closed => false,
            WindowState::Armed { expires_at_ms, .. } => {
                if now >= *expires_at_ms {
                    guard.state = WindowState::Closed;
                    guard.pending_admin_sas = None;
                    let _ = self.open_tx.send(false);
                    false
                } else {
                    true
                }
            }
        }
    }

    /// Subscribes to Pairing Mode open/close transitions (`pair=1` vs `pair=0`).
    pub fn subscribe_pairing_open(&self) -> watch::Receiver<bool> {
        self.open_tx.subscribe()
    }

    /// Returns the most recently completed Target pairing outcome (if any).
    pub fn last_outcome(&self) -> Option<PairingOutcome> {
        self.last_outcome
            .lock()
            .expect("outcome mutex poisoned")
            .clone()
    }

    /// Explicitly closes Pairing Mode immediately.
    pub fn close_window(&self) {
        let mut guard = self.inner.lock().expect("pairing mutex poisoned");
        guard.state = WindowState::Closed;
        guard.pending_admin_sas = None;
        let _ = self.open_tx.send(false);
    }

    /// Returns any in-flight Target `short_code` SAS challenge awaiting local Target owner confirmation.
    pub fn pending_sas(&self) -> Option<PendingSasInfo> {
        self.inner
            .lock()
            .expect("pairing mutex poisoned")
            .pending_admin_sas
            .as_ref()
            .map(|p| p.info.clone())
    }

    /// Delivers the local Target owner's approval/rejection of the active 6-digit SAS code.
    pub fn confirm_pending_sas(&self, approved: bool) -> Result<(), NodeError> {
        let pending = self
            .inner
            .lock()
            .expect("pairing mutex poisoned")
            .pending_admin_sas
            .take()
            .ok_or_else(|| {
                NodeError::InvalidArgument("no active SAS pairing confirmation is pending".into())
            })?;
        let _ = pending.tx.send(approved);
        Ok(())
    }

    fn close_if_window(&self, window_id: u64) {
        let mut guard = self.inner.lock().expect("pairing mutex poisoned");
        if matches!(guard.state, WindowState::Armed { window_id: wid, .. } if wid == window_id) {
            guard.state = WindowState::Closed;
            guard.pending_admin_sas = None;
            let _ = self.open_tx.send(false);
        }
    }

    /// Arms a 90 s (max) single-flight, single-shot Pairing Mode window locked to `pattern`.
    pub fn arm_window(
        &self,
        pattern: HandshakePattern,
        timeout_secs: u32,
    ) -> Result<(PairingSessionInfo, Option<QrPairingPayload>), NodeError> {
        if !self.node.can_bind_target_listener() {
            return Err(NodeError::RoleDenied(
                "This node is running in controller-only mode and cannot open Target Pairing Mode."
                    .into(),
            ));
        }
        if pattern == HandshakePattern::Ik {
            return Err(NodeError::InvalidArgument(
                "Pairing Mode requires `short-code` (Noise_XX) or `qr` (Noise_XXpsk3).".into(),
            ));
        }

        let bounded_secs = timeout_secs.clamp(1, MAX_PAIRING_WINDOW_SECS);
        let ttl_ms = u64::from(bounded_secs)
            .saturating_mul(1_000)
            .min(PAIRING_WINDOW_TTL_MS);
        let now_ms = self.clock.now_ms();
        let expires_at_ms = now_ms.saturating_add(ttl_ms);

        let psk = if pattern == HandshakePattern::XxPsk3 {
            let mut secret = Zeroizing::new([0u8; 32]);
            getrandom::getrandom(&mut *secret)
                .map_err(|e| NodeError::Keystore(format!("CSPRNG failed: {e}")))?;
            Some(secret)
        } else {
            None
        };

        // Rescan interfaces (single-flight) so hotspot/Wi-Fi changes after startup are picked up
        // automatically whenever Pairing Mode opens.
        let _ = self.refresh_lan_addrs();

        let mut guard = self.inner.lock().expect("pairing mutex poisoned");
        let lan_addrs = guard.lan_addrs.clone();
        if pattern == HandshakePattern::XxPsk3 && lan_addrs.is_empty() {
            return Err(NodeError::InvalidArgument(
                "Cannot start QR pairing: no LAN address found. Check that Wi-Fi or a local network is connected."
                    .into(),
            ));
        }
        let window_id = guard.next_window_id;
        guard.next_window_id = guard.next_window_id.saturating_add(1);

        let qr_obj = psk.as_ref().map(|secret| QrPairingPayload {
            node_id: *self.node.identity().node_id(),
            static_pubkey: *self.node.identity().public_key(),
            lan_addrs: lan_addrs.clone(),
            psk: secret.clone(),
        });

        guard.pending_admin_sas = None;
        guard.state = WindowState::Armed {
            window_id,
            pattern,
            psk,
            expires_at_ms,
            claimed: false,
        };
        drop(guard);

        let _ = self.open_tx.send(true);

        let pattern_label = match pattern {
            HandshakePattern::Xx => "short_code",
            HandshakePattern::XxPsk3 => "qr",
            HandshakePattern::Ik => unreachable!(),
        };
        let addr_strings: Vec<String> = lan_addrs.iter().map(ToString::to_string).collect();
        let addr_hint = if addr_strings.is_empty() {
            String::new()
        } else {
            format!(" Reachable at {}.", addr_strings.join(", "))
        };
        let qr_json = qr_obj
            .as_ref()
            .map(|q| q.encode_compact().as_str().to_owned());

        let info = PairingSessionInfo {
            pattern: pattern_label.into(),
            timeout_secs: bounded_secs,
            listen_addrs: addr_strings,
            qr_payload: qr_json,
            message: format!(
                "Pairing mode ({pattern_label}) open for {bounded_secs} seconds.{addr_hint}"
            ),
        };
        Ok((info, qr_obj))
    }

    async fn await_target_sas_confirmation(&self, peer_display_id: &str, sas_code: &str) -> bool {
        if let Some(hook) = &self.sas_hook {
            return hook.confirm_sas(peer_display_id, sas_code).await;
        }
        let (tx, rx) = oneshot::channel();
        {
            let mut guard = self.inner.lock().expect("pairing mutex poisoned");
            let expires_at_boottime_ms = match guard.state {
                WindowState::Armed { expires_at_ms, .. } => expires_at_ms,
                WindowState::Closed => self.clock.now_ms().saturating_add(PAIRING_WINDOW_TTL_MS),
            };
            guard.pending_admin_sas = Some(PendingAdminSas {
                info: PendingSasInfo {
                    peer_display_id: peer_display_id.to_owned(),
                    sas_code: sas_code.to_owned(),
                    expires_at_boottime_ms,
                },
                tx,
            });
        }
        rx.await.unwrap_or(false)
    }

    /// Handles an incoming `Xx` or `XxPsk3` TCP connection after the 5-byte preamble was read.
    ///
    /// Enforces single-flight, single-shot, mode-lock, and 90 s `CLOCK_BOOTTIME` window bounds.
    /// Returns `Err(())` whenever the socket must be silently dropped and recorded against rate limits.
    pub(crate) async fn handle_incoming_pairing(
        self: &Arc<Self>,
        stream: TcpStream,
        remote_addr: SocketAddr,
        preamble: Preamble,
    ) -> Result<PairingOutcome, ()> {
        let now_ms = self.clock.now_ms();
        let (window_id, psk, remaining_ms) = {
            let mut guard = self.inner.lock().expect("pairing mutex poisoned");
            match &mut guard.state {
                WindowState::Closed => return Err(()),
                WindowState::Armed {
                    window_id,
                    pattern,
                    psk,
                    expires_at_ms,
                    claimed,
                } => {
                    if now_ms >= *expires_at_ms {
                        guard.state = WindowState::Closed;
                        guard.pending_admin_sas = None;
                        let _ = self.open_tx.send(false);
                        return Err(());
                    }
                    if *claimed {
                        // Single-flight: reject any 2nd concurrent connection immediately
                        // without hijacking the active 1st attempt.
                        return Err(());
                    }
                    if preamble.pattern != *pattern {
                        // Mode-locked: close Pairing Mode immediately on pattern mismatch.
                        guard.state = WindowState::Closed;
                        guard.pending_admin_sas = None;
                        let _ = self.open_tx.send(false);
                        return Err(());
                    }
                    *claimed = true;
                    (
                        *window_id,
                        psk.clone(),
                        expires_at_ms.saturating_sub(now_ms),
                    )
                }
            }
        };

        // Single-shot guard: closes Pairing Mode unconditionally when this attempt finishes.
        struct SingleShotGuard {
            coord: Arc<PairingCoordinator>,
            window_id: u64,
        }
        impl Drop for SingleShotGuard {
            fn drop(&mut self) {
                self.coord.close_if_window(self.window_id);
            }
        }
        let _shot_guard = SingleShotGuard {
            coord: Arc::clone(self),
            window_id,
        };

        let total_budget = Duration::from_millis(remaining_ms.clamp(100, PAIRING_WINDOW_TTL_MS));
        let res = timeout(total_budget, async {
            match preamble.pattern {
                HandshakePattern::Xx => {
                    self.accept_short_code_xx(stream, remote_addr, preamble)
                        .await
                }
                HandshakePattern::XxPsk3 => {
                    let secret = psk.ok_or(())?;
                    self.accept_qr_xxpsk3(stream, remote_addr, preamble, &secret)
                        .await
                }
                HandshakePattern::Ik => Err(()),
            }
        })
        .await;

        match res {
            Ok(Ok(outcome)) => {
                *self.last_outcome.lock().expect("outcome mutex poisoned") = Some(outcome.clone());
                Ok(outcome)
            }
            _ => Err(()),
        }
    }

    async fn accept_short_code_xx(
        &self,
        stream: TcpStream,
        remote_addr: SocketAddr,
        preamble: Preamble,
    ) -> Result<PairingOutcome, ()> {
        let Some(tdb) = self.node.target_db() else {
            return Err(());
        };

        let preamble_bytes = preamble.to_bytes();
        let mut framed_raw = Framed::new(stream, wire_length_codec());

        let io_budget = Duration::from_millis(HANDSHAKE_TIMEOUT_MS);

        // Msg 1: -> e
        let msg1 = timeout(io_budget, framed_raw.next())
            .await
            .map_err(|_| ())?
            .ok_or(())?
            .map_err(|_| ())?;
        if msg1.len() > MAX_PAIRING_HANDSHAKE_PKT_LEN {
            return Err(());
        }

        let mut hs = snow::Builder::new(HandshakePattern::Xx.noise_params())
            .prologue(&preamble_bytes)
            .and_then(|b| b.local_private_key(self.node.identity().private_key()))
            .and_then(|b| b.build_responder())
            .map_err(|_| ())?;

        let mut scratch = [0u8; MAX_PAIRING_HANDSHAKE_PKT_LEN];
        let pt1_len = hs.read_message(&msg1, &mut scratch).map_err(|_| ())?;
        if pt1_len != 0 {
            return Err(());
        }

        // Msg 2: <- e, ee, s, es
        let mut msg2 = [0u8; MAX_PAIRING_HANDSHAKE_PKT_LEN];
        let msg2_len = hs.write_message(&[], &mut msg2).map_err(|_| ())?;
        timeout(
            io_budget,
            framed_raw.send(Bytes::copy_from_slice(&msg2[..msg2_len])),
        )
        .await
        .map_err(|_| ())?
        .map_err(|_| ())?;

        // Msg 3: -> s, se
        let msg3 = timeout(io_budget, framed_raw.next())
            .await
            .map_err(|_| ())?
            .ok_or(())?
            .map_err(|_| ())?;
        if msg3.len() > MAX_PAIRING_HANDSHAKE_PKT_LEN {
            return Err(());
        }
        let pt3_len = hs.read_message(&msg3, &mut scratch).map_err(|_| ())?;
        if pt3_len != 0 {
            return Err(());
        }

        let s_c: [u8; 32] = hs
            .get_remote_static()
            .ok_or(())?
            .try_into()
            .map_err(|_| ())?;
        let s_t = *self.node.identity().public_key();
        let handshake_hash: [u8; 32] = hs.get_handshake_hash().try_into().map_err(|_| ())?;

        let transport = hs.into_transport_mode().map_err(|_| ())?;
        let mut framed = upgrade_to_noise_framed(framed_raw, transport);

        // Encrypted Commit-Then-Reveal SAS exchange BEFORE computing or displaying any code:
        // 1. Read Controller's SasCommit (32 bytes)
        let commit_frame = timeout(io_budget, framed.next())
            .await
            .map_err(|_| ())?
            .ok_or(())?
            .map_err(|_| ())?;
        let Some(pb::frame::Body::SasCommit(sas_commit_msg)) = commit_frame.body else {
            return Err(());
        };
        let commit_c: [u8; 32] = sas_commit_msg
            .commit
            .as_slice()
            .try_into()
            .map_err(|_| ())?;

        // 2. Generate 256-bit Target nonce r_T and send SasRevealTarget
        let mut r_t = Zeroizing::new([0u8; 32]);
        getrandom::getrandom(&mut *r_t).map_err(|_| ())?;
        timeout(
            io_budget,
            framed.send(pb::Frame {
                freshness_token: None,
                body: Some(pb::frame::Body::SasRevealTarget(pb::SasRevealTarget {
                    nonce: r_t.to_vec(),
                })),
            }),
        )
        .await
        .map_err(|_| ())?
        .map_err(|_| ())?;

        // 3. Read Controller's SasRevealController (32-byte r_C) and verify commitment in constant time
        let reveal_frame = timeout(io_budget, framed.next())
            .await
            .map_err(|_| ())?
            .ok_or(())?
            .map_err(|_| ())?;
        let Some(pb::frame::Body::SasRevealController(mut reveal_c_msg)) = reveal_frame.body else {
            return Err(());
        };
        let mut r_c = Zeroizing::new([0u8; 32]);
        if reveal_c_msg.nonce.len() != 32 {
            reveal_c_msg.nonce.zeroize();
            return Err(());
        }
        r_c.copy_from_slice(&reveal_c_msg.nonce);
        reveal_c_msg.nonce.zeroize();

        if !verify_sas_commit(&commit_c, &s_c, &s_t, &r_c) {
            // Abort immediately on commitment mismatch before displaying any SAS code!
            return Err(());
        }

        // 4. Derive 6-digit zero-padded SAS and request local Target owner confirmation
        let (_, sas_code) = derive_sas_code(&handshake_hash, &s_c, &s_t, &r_c, &r_t);
        let (controller_node_id, controller_display_id) = derive_node_id(&s_c);

        let local_accepted = self
            .await_target_sas_confirmation(&controller_display_id, &sas_code)
            .await;

        timeout(
            io_budget,
            framed.send(pb::Frame {
                freshness_token: None,
                body: Some(pb::frame::Body::PairingConfirm(pb::PairingConfirm {
                    accepted: local_accepted,
                    version: local_peer_version(),
                    platform: local_peer_platform(),
                    listening_port: local_listening_port(&self.node),
                })),
            }),
        )
        .await
        .map_err(|_| ())?
        .map_err(|_| ())?;

        let peer_confirm_frame =
            timeout(Duration::from_millis(PAIRING_WINDOW_TTL_MS), framed.next())
                .await
                .map_err(|_| ())?
                .ok_or(())?
                .map_err(|_| ())?;
        let Some(pb::frame::Body::PairingConfirm(peer_confirm)) = peer_confirm_frame.body else {
            return Err(());
        };

        if !local_accepted || !peer_confirm.accepted {
            return Err(());
        }

        let digest = *blake3::hash(&controller_node_id).as_bytes();
        self.node
            .audit_db()
            .append(
                controller_node_id,
                "pair.short_code",
                pb::Status::Ok as u32,
                digest,
                boottime_now_ms(),
            )
            .map_err(|_| ())?;

        if controller_node_id == *self.node.identity().node_id() {
            return Err(());
        }
        let paired_at = now_unix_ms();
        let default_name = crate::display::node_id_phrase(&controller_node_id);
        // Save paired Controller with ZERO permissions (default deny-all) and clear any stale IK replay counter.
        tdb.upsert_paired_controller(&PairedControllerRecord {
            controller_node_id,
            display_id: controller_display_id.clone(),
            name: default_name.clone(),
            static_pubkey: s_c,
            paired_at_unix_ms: paired_at,
            revoked: false,
            version: peer_confirm.version.clone(),
            platform: peer_confirm.platform.clone(),
        })
        .map_err(|_| ())?;
        tdb.reset_ik_seen_counter(&controller_node_id)
            .map_err(|_| ())?;
        let _ = tdb.touch_controller_last_seen(&controller_node_id, paired_at);
        // On Dual nodes, mirror the verified peer into controller.db so a single pairing
        // establishes bidirectional trust (still with ZERO granted permissions).
        if let Some(cdb) = self.node.controller_db() {
            let _ = cdb.upsert_peer(&PeerRecord {
                node_id: controller_node_id,
                display_id: controller_display_id.clone(),
                name: default_name,
                static_pubkey: s_c,
                paired_at_unix_ms: paired_at,
                revoked: false,
                version: peer_confirm.version,
                platform: peer_confirm.platform,
            });
            let _ = cdb.touch_peer_last_seen(&controller_node_id, paired_at);
            record_initiator_endpoint(
                cdb,
                &controller_node_id,
                remote_addr.ip(),
                peer_confirm.listening_port,
            );
        }

        Ok(PairingOutcome {
            peer_node_id: controller_node_id,
            peer_display_id: controller_display_id,
            peer_static_pubkey: s_c,
            remote_addr,
        })
    }

    async fn accept_qr_xxpsk3(
        &self,
        stream: TcpStream,
        remote_addr: SocketAddr,
        preamble: Preamble,
        psk: &[u8; 32],
    ) -> Result<PairingOutcome, ()> {
        let Some(tdb) = self.node.target_db() else {
            return Err(());
        };

        let preamble_bytes = preamble.to_bytes();
        let mut framed_raw = Framed::new(stream, wire_length_codec());
        let io_budget = Duration::from_millis(HANDSHAKE_TIMEOUT_MS);

        // Msg 1: -> e
        let msg1 = timeout(io_budget, framed_raw.next())
            .await
            .map_err(|_| ())?
            .ok_or(())?
            .map_err(|_| ())?;
        if msg1.len() > MAX_PAIRING_HANDSHAKE_PKT_LEN {
            return Err(());
        }

        let mut hs = snow::Builder::new(HandshakePattern::XxPsk3.noise_params())
            .prologue(&preamble_bytes)
            .and_then(|b| b.local_private_key(self.node.identity().private_key()))
            .and_then(|b| b.psk(3, psk))
            .and_then(|b| b.build_responder())
            .map_err(|_| ())?;

        let mut scratch = [0u8; MAX_PAIRING_HANDSHAKE_PKT_LEN];
        let pt1_len = hs.read_message(&msg1, &mut scratch).map_err(|_| ())?;
        if pt1_len != 0 {
            return Err(());
        }

        // Msg 2: <- e, ee, s, es
        let mut msg2 = [0u8; MAX_PAIRING_HANDSHAKE_PKT_LEN];
        let msg2_len = hs.write_message(&[], &mut msg2).map_err(|_| ())?;
        timeout(
            io_budget,
            framed_raw.send(Bytes::copy_from_slice(&msg2[..msg2_len])),
        )
        .await
        .map_err(|_| ())?
        .map_err(|_| ())?;

        // Msg 3: -> s, se, psk (verifies 256-bit PSK)
        let msg3 = timeout(io_budget, framed_raw.next())
            .await
            .map_err(|_| ())?
            .ok_or(())?
            .map_err(|_| ())?;
        if msg3.len() > MAX_PAIRING_HANDSHAKE_PKT_LEN {
            return Err(());
        }
        let pt3_len = hs.read_message(&msg3, &mut scratch).map_err(|_| ())?;
        if pt3_len != 0 {
            return Err(());
        }

        let s_c: [u8; 32] = hs
            .get_remote_static()
            .ok_or(())?
            .try_into()
            .map_err(|_| ())?;
        let (controller_node_id, controller_display_id) = derive_node_id(&s_c);

        let transport = hs.into_transport_mode().map_err(|_| ())?;
        let mut framed = upgrade_to_noise_framed(framed_raw, transport);

        // Exchange encrypted PairingConfirm so both Peers confirm completion before saving keys.
        let peer_confirm_frame = timeout(io_budget, framed.next())
            .await
            .map_err(|_| ())?
            .ok_or(())?
            .map_err(|_| ())?;
        let Some(pb::frame::Body::PairingConfirm(peer_confirm)) = peer_confirm_frame.body else {
            return Err(());
        };
        if !peer_confirm.accepted {
            return Err(());
        }

        timeout(
            io_budget,
            framed.send(pb::Frame {
                freshness_token: None,
                body: Some(pb::frame::Body::PairingConfirm(pb::PairingConfirm {
                    accepted: true,
                    version: local_peer_version(),
                    platform: local_peer_platform(),
                    listening_port: local_listening_port(&self.node),
                })),
            }),
        )
        .await
        .map_err(|_| ())?
        .map_err(|_| ())?;

        let digest = *blake3::hash(&controller_node_id).as_bytes();
        self.node
            .audit_db()
            .append(
                controller_node_id,
                "pair.qr",
                pb::Status::Ok as u32,
                digest,
                boottime_now_ms(),
            )
            .map_err(|_| ())?;

        if controller_node_id == *self.node.identity().node_id() {
            return Err(());
        }
        let paired_at = now_unix_ms();
        let default_name = crate::display::node_id_phrase(&controller_node_id);
        // Save paired Controller with ZERO permissions (default deny-all) and clear any stale IK replay counter.
        tdb.upsert_paired_controller(&PairedControllerRecord {
            controller_node_id,
            display_id: controller_display_id.clone(),
            name: default_name.clone(),
            static_pubkey: s_c,
            paired_at_unix_ms: paired_at,
            revoked: false,
            version: peer_confirm.version.clone(),
            platform: peer_confirm.platform.clone(),
        })
        .map_err(|_| ())?;
        tdb.reset_ik_seen_counter(&controller_node_id)
            .map_err(|_| ())?;
        let _ = tdb.touch_controller_last_seen(&controller_node_id, paired_at);
        // On Dual nodes, mirror the verified peer into controller.db so a single pairing
        // establishes bidirectional trust (still with ZERO granted permissions).
        if let Some(cdb) = self.node.controller_db() {
            let _ = cdb.upsert_peer(&PeerRecord {
                node_id: controller_node_id,
                display_id: controller_display_id.clone(),
                name: default_name,
                static_pubkey: s_c,
                paired_at_unix_ms: paired_at,
                revoked: false,
                version: peer_confirm.version,
                platform: peer_confirm.platform,
            });
            let _ = cdb.touch_peer_last_seen(&controller_node_id, paired_at);
            record_initiator_endpoint(
                cdb,
                &controller_node_id,
                remote_addr.ip(),
                peer_confirm.listening_port,
            );
        }

        Ok(PairingOutcome {
            peer_node_id: controller_node_id,
            peer_display_id: controller_display_id,
            peer_static_pubkey: s_c,
            remote_addr,
        })
    }
}

impl PairingHandler for PairingCoordinator {
    fn start_pairing(
        &self,
        pattern: HandshakePattern,
        timeout_secs: u32,
    ) -> BoxFuture<'_, Result<PairingSessionInfo, NodeError>> {
        let res = self.arm_window(pattern, timeout_secs).map(|(info, _)| info);
        Box::pin(async move { res })
    }

    fn pending_sas(&self) -> Option<PendingSasInfo> {
        PairingCoordinator::pending_sas(self)
    }

    fn is_pairing_open(&self) -> bool {
        PairingCoordinator::is_pairing_open(self)
    }

    fn cancel_window(&self) {
        self.close_window();
    }

    fn confirm_pending_sas(&self, approved: bool) -> Result<(), NodeError> {
        PairingCoordinator::confirm_pending_sas(self, approved)
    }
}

/// Controller-side `short_code` (`Noise_XX` + encrypted commit-then-reveal SAS) pairing initiator.
///
/// `confirm_sas(peer_display_id, zero_padded_6_digit_code)` is invoked *only after* the encrypted
/// commit-then-reveal exchange succeeds. Trust is persisted only if both Controller and Target accept.
pub async fn pair_with_short_code<F, Fut>(
    controller_node: &OfoNode,
    addr: SocketAddr,
    peer_name: &str,
    confirm_sas: F,
) -> Result<PairingOutcome, TransportError>
where
    F: FnOnce(String, String) -> Fut,
    Fut: Future<Output = bool>,
{
    let Some(cdb) = controller_node.controller_db() else {
        return Err(TransportError::RoleDenied(
            "This node is running in target-only mode and cannot initiate Controller pairing."
                .into(),
        ));
    };

    if !crate::transport::discovery::is_local_or_private_ip(addr.ip()) {
        return Err(TransportError::Io(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("Refusing non-local pairing address {addr}: Ofo is strictly LAN-only."),
        )));
    }
    let io_budget = Duration::from_millis(HANDSHAKE_TIMEOUT_MS);
    let (_connected_addr, mut stream) = timeout(
        io_budget,
        crate::transport::discovery::connect_tcp_local(addr),
    )
    .await
    .map_err(|_| {
        TransportError::Io(io::Error::new(
            io::ErrorKind::TimedOut,
            format!("TCP connect to {addr} timed out after {HANDSHAKE_TIMEOUT_MS} ms."),
        ))
    })?
    .map_err(|e| classify_connect_io_error(addr, e))?;
    let _ = stream.set_nodelay(true);

    let preamble = Preamble::new(HandshakePattern::Xx);
    let preamble_bytes = preamble.to_bytes();

    let mut hs = snow::Builder::new(HandshakePattern::Xx.noise_params())
        .prologue(&preamble_bytes)?
        .local_private_key(controller_node.identity().private_key())?
        .build_initiator()?;

    // Msg 1: -> e
    let mut msg1 = [0u8; MAX_PAIRING_HANDSHAKE_PKT_LEN];
    let msg1_len = hs.write_message(&[], &mut msg1)?;
    timeout(io_budget, stream.write_all(&preamble_bytes))
        .await
        .map_err(|_| TransportError::HandshakeDroppedOrTimeout { addr })?
        .map_err(|e| classify_connect_io_error(addr, e))?;

    let mut framed_raw = Framed::new(stream, wire_length_codec());
    timeout(
        io_budget,
        framed_raw.send(Bytes::copy_from_slice(&msg1[..msg1_len])),
    )
    .await
    .map_err(|_| TransportError::HandshakeDroppedOrTimeout { addr })?
    .map_err(|e| classify_connect_io_error(addr, e))?;

    // Msg 2: <- e, ee, s, es
    let msg2 = timeout(io_budget, framed_raw.next())
        .await
        .map_err(|_| TransportError::HandshakeDroppedOrTimeout { addr })?
        .ok_or(TransportError::HandshakeDroppedOrTimeout { addr })?
        .map_err(|e| classify_connect_io_error(addr, e))?;
    if msg2.len() > MAX_PAIRING_HANDSHAKE_PKT_LEN {
        return Err(TransportError::HandshakeDroppedOrTimeout { addr });
    }
    let mut scratch = [0u8; MAX_PAIRING_HANDSHAKE_PKT_LEN];
    let pt2_len = hs
        .read_message(&msg2, &mut scratch)
        .map_err(|_| TransportError::HandshakeDroppedOrTimeout { addr })?;
    if pt2_len != 0 {
        return Err(TransportError::HandshakeDroppedOrTimeout { addr });
    }

    let s_t: [u8; 32] = hs
        .get_remote_static()
        .ok_or(TransportError::HandshakeDroppedOrTimeout { addr })?
        .try_into()
        .map_err(|_| TransportError::HandshakeDroppedOrTimeout { addr })?;

    // Msg 3: -> s, se
    let mut msg3 = [0u8; MAX_PAIRING_HANDSHAKE_PKT_LEN];
    let msg3_len = hs.write_message(&[], &mut msg3)?;
    timeout(
        io_budget,
        framed_raw.send(Bytes::copy_from_slice(&msg3[..msg3_len])),
    )
    .await
    .map_err(|_| TransportError::HandshakeDroppedOrTimeout { addr })?
    .map_err(|e| classify_connect_io_error(addr, e))?;

    let handshake_hash: [u8; 32] = hs
        .get_handshake_hash()
        .try_into()
        .map_err(|_| TransportError::HandshakeDroppedOrTimeout { addr })?;
    let transport = hs.into_transport_mode()?;
    let mut framed = upgrade_to_noise_framed(framed_raw, transport);

    // Encrypted Commit-Then-Reveal SAS exchange BEFORE computing or displaying any code:
    let s_c = *controller_node.identity().public_key();
    let mut r_c = Zeroizing::new([0u8; 32]);
    getrandom::getrandom(&mut *r_c).map_err(|e| {
        NodeError::Keystore(format!("CSPRNG failed during SAS commit generation: {e}"))
    })?;
    let commit_c = derive_sas_commit(&s_c, &s_t, &r_c);

    // 1. Send SasCommit
    timeout(
        io_budget,
        framed.send(pb::Frame {
            freshness_token: None,
            body: Some(pb::frame::Body::SasCommit(pb::SasCommit {
                commit: commit_c.to_vec(),
            })),
        }),
    )
    .await
    .map_err(|_| TransportError::HandshakeDroppedOrTimeout { addr })??;

    // 2. Receive Target's 32-byte r_T
    let reveal_t_frame = timeout(io_budget, framed.next())
        .await
        .map_err(|_| TransportError::HandshakeDroppedOrTimeout { addr })?
        .ok_or(TransportError::HandshakeDroppedOrTimeout { addr })??;
    let Some(pb::frame::Body::SasRevealTarget(mut reveal_t_msg)) = reveal_t_frame.body else {
        return Err(TransportError::HandshakeDroppedOrTimeout { addr });
    };
    if reveal_t_msg.nonce.len() != 32 {
        reveal_t_msg.nonce.zeroize();
        return Err(TransportError::HandshakeDroppedOrTimeout { addr });
    }
    let mut r_t = Zeroizing::new([0u8; 32]);
    r_t.copy_from_slice(&reveal_t_msg.nonce);
    reveal_t_msg.nonce.zeroize();

    // 3. Reveal 32-byte r_C
    timeout(
        io_budget,
        framed.send(pb::Frame {
            freshness_token: None,
            body: Some(pb::frame::Body::SasRevealController(
                pb::SasRevealController {
                    nonce: r_c.to_vec(),
                },
            )),
        }),
    )
    .await
    .map_err(|_| TransportError::HandshakeDroppedOrTimeout { addr })??;

    // 4. Derive 6-digit zero-padded SAS and ask Controller user to confirm
    let (_, sas_code) = derive_sas_code(&handshake_hash, &s_c, &s_t, &r_c, &r_t);
    let (target_node_id, target_display_id) = derive_node_id(&s_t);
    let local_accepted = confirm_sas(target_display_id.clone(), sas_code).await;

    timeout(
        io_budget,
        framed.send(pb::Frame {
            freshness_token: None,
            body: Some(pb::frame::Body::PairingConfirm(pb::PairingConfirm {
                accepted: local_accepted,
                version: local_peer_version(),
                platform: local_peer_platform(),
                listening_port: local_listening_port(controller_node),
            })),
        }),
    )
    .await
    .map_err(|_| TransportError::HandshakeDroppedOrTimeout { addr })??;

    let peer_confirm_frame = timeout(Duration::from_millis(PAIRING_WINDOW_TTL_MS), framed.next())
        .await
        .map_err(|_| TransportError::HandshakeDroppedOrTimeout { addr })?
        .ok_or(TransportError::HandshakeDroppedOrTimeout { addr })??;
    let Some(pb::frame::Body::PairingConfirm(peer_confirm)) = peer_confirm_frame.body else {
        return Err(TransportError::HandshakeDroppedOrTimeout { addr });
    };

    if !local_accepted || !peer_confirm.accepted {
        return Err(TransportError::PeerUnknownOrRevoked(
            "pairing code was rejected".into(),
        ));
    }

    let now_boottime = boottime_now_ms();
    let digest = *blake3::hash(&target_node_id).as_bytes();
    controller_node.audit_db().append(
        target_node_id,
        "pair.short_code",
        pb::Status::Ok as u32,
        digest,
        now_boottime,
    )?;
    let paired_at = now_unix_ms();
    let stored_name = if peer_name.trim().is_empty() {
        crate::display::node_id_phrase(&target_node_id)
    } else {
        peer_name.trim().to_owned()
    };
    if target_node_id == *controller_node.identity().node_id() {
        return Err(TransportError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Cannot pair a node with itself.",
        )));
    }
    cdb.upsert_peer(&PeerRecord {
        node_id: target_node_id,
        display_id: target_display_id.clone(),
        name: stored_name.clone(),
        static_pubkey: s_t,
        paired_at_unix_ms: paired_at,
        revoked: false,
        version: peer_confirm.version.clone(),
        platform: peer_confirm.platform.clone(),
    })?;
    cdb.record_authenticated_endpoint(&target_node_id, &addr.to_string(), now_boottime)?;
    let _ = cdb.touch_peer_last_seen(&target_node_id, paired_at);
    // On Dual nodes, mirror the verified peer into target.db with ZERO grants.
    if let Some(tdb) = controller_node.target_db() {
        let _ = tdb.upsert_paired_controller(&PairedControllerRecord {
            controller_node_id: target_node_id,
            display_id: target_display_id.clone(),
            name: stored_name,
            static_pubkey: s_t,
            paired_at_unix_ms: paired_at,
            revoked: false,
            version: peer_confirm.version,
            platform: peer_confirm.platform,
        });
        let _ = tdb.reset_ik_seen_counter(&target_node_id);
        let _ = tdb.touch_controller_last_seen(&target_node_id, paired_at);
    }

    Ok(PairingOutcome {
        peer_node_id: target_node_id,
        peer_display_id: target_display_id,
        peer_static_pubkey: s_t,
        remote_addr: addr,
    })
}

/// Controller-side `qr` (`Noise_XXpsk3`) pairing initiator.
///
/// Invariants enforced:
/// - **Never** falls back or downgrades to `short_code` (`Noise_XX`).
/// - Verifies Target's received static key `s_T` matches `qr.static_pubkey` in constant time
///   *before* sending Message 3 (`-> s, se, psk`).
pub async fn pair_with_qr(
    controller_node: &OfoNode,
    qr: &QrPairingPayload,
    override_addr: Option<SocketAddr>,
    peer_name: &str,
) -> Result<PairingOutcome, TransportError> {
    let Some(cdb) = controller_node.controller_db() else {
        return Err(TransportError::RoleDenied(
            "This node is running in target-only mode and cannot initiate Controller pairing."
                .into(),
        ));
    };

    let (derived_id, target_display_id) = derive_node_id(&qr.static_pubkey);
    if blake3::Hash::from_bytes(derived_id) != blake3::Hash::from_bytes(qr.node_id) {
        return Err(TransportError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            "Scanned QR static_pubkey does not match QR node_id.",
        )));
    }

    let candidates: Vec<SocketAddr> = match override_addr {
        Some(a) => vec![a],
        None => qr.lan_addrs.clone(),
    };
    if candidates.is_empty() {
        return Err(TransportError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "QR payload has no LAN address and no explicit IP:PORT was supplied.",
        )));
    }
    for cand in &candidates {
        if !crate::transport::discovery::is_local_or_private_ip(cand.ip()) {
            return Err(TransportError::Io(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("Refusing non-local pairing address {cand}: Ofo is strictly LAN-only."),
            )));
        }
    }

    let io_budget = Duration::from_millis(HANDSHAKE_TIMEOUT_MS);
    // Use a shorter per-address connect timeout when trying multiple QR addresses so an
    // unreachable secondary interface (e.g. cellular/bridge) does not stall pairing for 5 s.
    let connect_budget = if candidates.len() > 1 {
        Duration::from_millis(2_000)
    } else {
        io_budget
    };
    let total = candidates.len();
    let mut connected: Option<(SocketAddr, TcpStream)> = None;
    let mut last_err: Option<TransportError> = None;
    for (idx, cand) in candidates.into_iter().enumerate() {
        eprintln!(
            "ofo pairing: attempt {}/{total} connecting to {cand}",
            idx + 1
        );
        match timeout(
            connect_budget,
            crate::transport::discovery::connect_tcp_local(cand),
        )
        .await
        {
            Ok(Ok((connected_addr, s))) => {
                eprintln!("ofo pairing: connected to {connected_addr}");
                connected = Some((connected_addr, s));
                break;
            }
            Ok(Err(e)) => {
                let err = classify_connect_io_error(cand, e);
                eprintln!(
                    "ofo pairing: attempt {}/{total} to {cand} failed: {err}",
                    idx + 1
                );
                last_err = Some(err);
            }
            Err(_) => {
                let ms = connect_budget.as_millis();
                eprintln!(
                    "ofo pairing: attempt {}/{total} to {cand} timed out after {ms} ms",
                    idx + 1
                );
                last_err = Some(TransportError::Io(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("TCP connect to {cand} timed out after {ms} ms."),
                )));
            }
        }
    }
    let (addr, mut stream) = connected.ok_or_else(|| {
        last_err.unwrap_or_else(|| {
            TransportError::Io(io::Error::new(
                io::ErrorKind::NotConnected,
                "No reachable LAN address in QR payload.",
            ))
        })
    })?;
    let _ = stream.set_nodelay(true);

    // Strictly `XxPsk3` — never downgrade to `Xx`.
    let preamble = Preamble::new(HandshakePattern::XxPsk3);
    let preamble_bytes = preamble.to_bytes();

    let mut hs = snow::Builder::new(HandshakePattern::XxPsk3.noise_params())
        .prologue(&preamble_bytes)?
        .local_private_key(controller_node.identity().private_key())?
        .psk(3, &qr.psk)?
        .build_initiator()?;

    // Msg 1: -> e
    let mut msg1 = [0u8; MAX_PAIRING_HANDSHAKE_PKT_LEN];
    let msg1_len = hs.write_message(&[], &mut msg1)?;
    timeout(io_budget, stream.write_all(&preamble_bytes))
        .await
        .map_err(|_| TransportError::HandshakeDroppedOrTimeout { addr })?
        .map_err(|e| classify_connect_io_error(addr, e))?;

    let mut framed_raw = Framed::new(stream, wire_length_codec());
    timeout(
        io_budget,
        framed_raw.send(Bytes::copy_from_slice(&msg1[..msg1_len])),
    )
    .await
    .map_err(|_| TransportError::HandshakeDroppedOrTimeout { addr })?
    .map_err(|e| classify_connect_io_error(addr, e))?;

    // Msg 2: <- e, ee, s, es
    let msg2 = timeout(io_budget, framed_raw.next())
        .await
        .map_err(|_| TransportError::HandshakeDroppedOrTimeout { addr })?
        .ok_or(TransportError::HandshakeDroppedOrTimeout { addr })?
        .map_err(|e| classify_connect_io_error(addr, e))?;
    if msg2.len() > MAX_PAIRING_HANDSHAKE_PKT_LEN {
        return Err(TransportError::HandshakeDroppedOrTimeout { addr });
    }
    let mut scratch = [0u8; MAX_PAIRING_HANDSHAKE_PKT_LEN];
    let pt2_len = hs
        .read_message(&msg2, &mut scratch)
        .map_err(|_| TransportError::HandshakeDroppedOrTimeout { addr })?;
    if pt2_len != 0 {
        return Err(TransportError::HandshakeDroppedOrTimeout { addr });
    }

    // Verify Target's static key matches scanned QR static_pubkey BEFORE sending Msg 3!
    let received_s_t: [u8; 32] = hs
        .get_remote_static()
        .ok_or(TransportError::HandshakeDroppedOrTimeout { addr })?
        .try_into()
        .map_err(|_| TransportError::HandshakeDroppedOrTimeout { addr })?;
    if blake3::Hash::from_bytes(received_s_t) != blake3::Hash::from_bytes(qr.static_pubkey) {
        return Err(TransportError::PeerUnknownOrRevoked(
            "Target static key did not match scanned QR code".into(),
        ));
    }

    // Msg 3: -> s, se, psk
    let mut msg3 = [0u8; MAX_PAIRING_HANDSHAKE_PKT_LEN];
    let msg3_len = hs.write_message(&[], &mut msg3)?;
    timeout(
        io_budget,
        framed_raw.send(Bytes::copy_from_slice(&msg3[..msg3_len])),
    )
    .await
    .map_err(|_| TransportError::HandshakeDroppedOrTimeout { addr })?
    .map_err(|e| classify_connect_io_error(addr, e))?;

    let transport = hs.into_transport_mode()?;
    let mut framed = upgrade_to_noise_framed(framed_raw, transport);

    // Exchange encrypted PairingConfirm so PSK verification on Target is confirmed before saving.
    timeout(
        io_budget,
        framed.send(pb::Frame {
            freshness_token: None,
            body: Some(pb::frame::Body::PairingConfirm(pb::PairingConfirm {
                accepted: true,
                version: local_peer_version(),
                platform: local_peer_platform(),
                listening_port: local_listening_port(controller_node),
            })),
        }),
    )
    .await
    .map_err(|_| TransportError::HandshakeDroppedOrTimeout { addr })??;

    let peer_confirm_frame = timeout(io_budget, framed.next())
        .await
        .map_err(|_| TransportError::HandshakeDroppedOrTimeout { addr })?
        .ok_or(TransportError::HandshakeDroppedOrTimeout { addr })??;
    let Some(pb::frame::Body::PairingConfirm(peer_confirm)) = peer_confirm_frame.body else {
        return Err(TransportError::HandshakeDroppedOrTimeout { addr });
    };
    if !peer_confirm.accepted {
        return Err(TransportError::HandshakeDroppedOrTimeout { addr });
    }

    let now_boottime = boottime_now_ms();
    let digest = *blake3::hash(&qr.node_id).as_bytes();
    controller_node.audit_db().append(
        qr.node_id,
        "pair.qr",
        pb::Status::Ok as u32,
        digest,
        now_boottime,
    )?;
    let paired_at = now_unix_ms();
    if qr.node_id == *controller_node.identity().node_id() {
        return Err(TransportError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Cannot pair a node with itself.",
        )));
    }
    let stored_name = if peer_name.trim().is_empty() {
        crate::display::node_id_phrase(&qr.node_id)
    } else {
        peer_name.trim().to_owned()
    };
    cdb.upsert_peer(&PeerRecord {
        node_id: qr.node_id,
        display_id: target_display_id.clone(),
        name: stored_name.clone(),
        static_pubkey: qr.static_pubkey,
        paired_at_unix_ms: paired_at,
        revoked: false,
        version: peer_confirm.version.clone(),
        platform: peer_confirm.platform.clone(),
    })?;
    cdb.record_authenticated_endpoint(&qr.node_id, &addr.to_string(), now_boottime)?;
    let _ = cdb.touch_peer_last_seen(&qr.node_id, paired_at);
    // On Dual nodes, mirror the verified peer into target.db with ZERO grants.
    if let Some(tdb) = controller_node.target_db() {
        let _ = tdb.upsert_paired_controller(&PairedControllerRecord {
            controller_node_id: qr.node_id,
            display_id: target_display_id.clone(),
            name: stored_name,
            static_pubkey: qr.static_pubkey,
            paired_at_unix_ms: paired_at,
            revoked: false,
            version: peer_confirm.version,
            platform: peer_confirm.platform,
        });
        let _ = tdb.reset_ik_seen_counter(&qr.node_id);
        let _ = tdb.touch_controller_last_seen(&qr.node_id, paired_at);
    }

    Ok(PairingOutcome {
        peer_node_id: qr.node_id,
        peer_display_id: target_display_id,
        peer_static_pubkey: qr.static_pubkey,
        remote_addr: addr,
    })
}

fn local_peer_version() -> String {
    "0.1.0".to_owned()
}

fn local_peer_platform() -> String {
    std::env::consts::OS.to_owned()
}

fn local_listening_port(node: &OfoNode) -> u32 {
    if !node.mode().has_target() {
        return 0;
    }
    super::config::PersistedTransportConfig::load(node.data_dir())
        .ok()
        .flatten()
        .map(|c| u32::from(c.port))
        .unwrap_or(u32::from(ofo_proto::DEFAULT_TCP_PORT))
}

fn record_initiator_endpoint(
    cdb: &crate::db::ControllerDb,
    peer_node_id: &[u8; 32],
    remote_ip: std::net::IpAddr,
    listening_port: u32,
) {
    if listening_port == 0 {
        return;
    }
    if let Ok(port) = u16::try_from(listening_port) {
        let endpoint = SocketAddr::new(remote_ip, port);
        let _ = cdb.record_authenticated_endpoint(
            peer_node_id,
            &endpoint.to_string(),
            boottime_now_ms(),
        );
    }
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(1)
}
