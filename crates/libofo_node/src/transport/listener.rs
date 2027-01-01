//! Target LAN TCP listener (`Noise_IK` responder, per-IP rate limiting, silent drop on
//! unauthenticated/replayed handshakes, and live revocation checks).

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ofo_proto::{HandshakePattern, PROTOCOL_VERSION, Preamble, pb};
use tokio::io::AsyncReadExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, watch};
use tokio::time::{Instant as TokioInstant, sleep_until, timeout};

use crate::clock::boottime_now_ms;
use crate::runtime::{CommandContext, NodeRuntime};
use crate::transport::config::{
    BoundPortInfo, HANDSHAKE_TIMEOUT_MS, IpHandshakeRateLimiter, bind_target_tcp_listener,
};
use crate::transport::error::TransportError;
use crate::transport::ik::{IkSession, accept_ik_after_preamble};
use crate::transport::pairing::PairingCoordinator;

/// Target TCP listener serving authenticated remote Controllers over `Noise_IK`
/// and single-flight Pairing Mode over `Noise_XX` / `Noise_XXpsk3`.
pub struct TargetTcpListener {
    listener: TcpListener,
    bound: BoundPortInfo,
    runtime: Arc<dyn NodeRuntime>,
    rate_limiter: Arc<IpHandshakeRateLimiter>,
    pairing: Option<Arc<PairingCoordinator>>,
    next_session_id: Arc<AtomicU64>,
    idle_timeout_ms: Option<u64>,
}

impl TargetTcpListener {
    /// Binds a Target TCP listener on `bind_ip` (rejecting `controller`-only Nodes).
    pub async fn bind(
        runtime: Arc<dyn NodeRuntime>,
        bind_ip: IpAddr,
        preferred_port: Option<u16>,
    ) -> Result<Self, TransportError> {
        let (listener, bound) =
            bind_target_tcp_listener(runtime.node(), bind_ip, preferred_port).await?;
        Ok(Self {
            listener,
            bound,
            runtime,
            rate_limiter: Arc::new(IpHandshakeRateLimiter::default()),
            pairing: None,
            next_session_id: Arc::new(AtomicU64::new(1)),
            idle_timeout_ms: None,
        })
    }

    /// Attaches a single-flight, mode-locked [`PairingCoordinator`] to handle `Xx` / `XxPsk3` attempts.
    pub fn with_pairing_coordinator(mut self, pairing: Arc<PairingCoordinator>) -> Self {
        pairing.set_bound_addr(self.bound.local_addr);
        self.pairing = Some(pairing);
        self
    }

    /// Overrides the default per-IP failed handshake rate limiter.
    pub fn with_rate_limiter(mut self, rate_limiter: Arc<IpHandshakeRateLimiter>) -> Self {
        self.rate_limiter = rate_limiter;
        self
    }

    /// Overrides the session inactivity timeout from the node settings.
    pub fn with_idle_timeout_ms(mut self, idle_timeout_ms: u64) -> Self {
        self.idle_timeout_ms = Some(idle_timeout_ms.max(1));
        self
    }

    pub const fn local_addr(&self) -> SocketAddr {
        self.bound.local_addr
    }

    pub const fn bound_info(&self) -> &BoundPortInfo {
        &self.bound
    }

    pub fn rate_limiter(&self) -> &Arc<IpHandshakeRateLimiter> {
        &self.rate_limiter
    }

    /// Accepts incoming LAN connections until `shutdown` signals `true`.
    pub async fn serve(self, mut shutdown: watch::Receiver<bool>) -> Result<(), TransportError> {
        let pending = Arc::new(Mutex::new(HashMap::new()));
        let handler = Arc::new(ConnectionHandler {
            runtime: self.runtime,
            rate_limiter: self.rate_limiter,
            pairing: self.pairing,
            session_seq: self.next_session_id,
            idle_timeout_ms: self.idle_timeout_ms,
            sessions: Arc::new(Mutex::new(HashMap::new())),
        });
        loop {
            tokio::select! {
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
                accept_res = self.listener.accept() => {
                    let (stream, peer_addr) = match accept_res {
                        Ok(accepted) => accepted,
                        Err(_) => {
                            // e.g. out of file descriptors: back off, keep serving.
                            tokio::time::sleep(ACCEPT_RETRY_DELAY).await;
                            continue;
                        }
                    };
                    if handler
                        .rate_limiter
                        .is_blocked(peer_addr.ip(), boottime_now_ms())
                    {
                        // Silent drop with zero error payload when rate-limited.
                        drop(stream);
                        continue;
                    }
                    let Some(slot) = HandshakeSlot::acquire(&pending, peer_addr.ip()) else {
                        drop(stream);
                        continue;
                    };
                    let handler = Arc::clone(&handler);
                    tokio::spawn(async move {
                        handler.handle_incoming_tcp(stream, peer_addr, slot).await;
                    });
                }
            }
        }
        Ok(())
    }
}

/// Caps on connections that have not yet authenticated.
pub const MAX_PENDING_HANDSHAKES: usize = 64;
pub const MAX_PENDING_HANDSHAKES_PER_IP: usize = 8;
const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(100);
const REVOCATION_CHECK_INTERVAL: Duration = Duration::from_millis(500);
const HANDSHAKE_LOG_COOLDOWN_MS: u64 = 60_000;

fn log_handshake_failure(peer_ip: IpAddr, reason: &str) {
    static LAST_LOG_MS: AtomicU64 = AtomicU64::new(0);
    static SUPPRESSED: AtomicU64 = AtomicU64::new(0);

    let now = boottime_now_ms();
    let last = LAST_LOG_MS.load(Ordering::Relaxed);
    if now.saturating_sub(last) < HANDSHAKE_LOG_COOLDOWN_MS
        || LAST_LOG_MS
            .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
            .is_err()
    {
        SUPPRESSED.fetch_add(1, Ordering::Relaxed);
        return;
    }
    let suppressed = SUPPRESSED.swap(0, Ordering::Relaxed);
    if suppressed > 0 {
        eprintln!(
            "ofo listener: handshake failed from {peer_ip}: {reason} ({suppressed} suppressed)"
        );
    } else {
        eprintln!("ofo listener: handshake failed from {peer_ip}: {reason}");
    }
}

type Pending = Arc<Mutex<HashMap<IpAddr, usize>>>;

struct HandshakeSlot {
    pending: Pending,
    ip: IpAddr,
}

impl HandshakeSlot {
    fn acquire(pending: &Pending, ip: IpAddr) -> Option<Self> {
        let mut map = pending.lock().expect("pending mutex poisoned");
        if map.values().sum::<usize>() >= MAX_PENDING_HANDSHAKES
            || map.get(&ip).copied().unwrap_or(0) >= MAX_PENDING_HANDSHAKES_PER_IP
        {
            return None;
        }
        *map.entry(ip).or_insert(0) += 1;
        Some(Self {
            pending: Arc::clone(pending),
            ip,
        })
    }
}

impl Drop for HandshakeSlot {
    fn drop(&mut self) {
        let mut map = self.pending.lock().expect("pending mutex poisoned");
        if let Some(n) = map.get_mut(&self.ip) {
            *n -= 1;
            if *n == 0 {
                map.remove(&self.ip);
            }
        }
    }
}

type Sessions = Arc<Mutex<HashMap<[u8; 32], VecDeque<(u64, Arc<Notify>)>>>>;

/// One authenticated session's place in its Controller's quota. A new session always
/// gets in (so Kill can); the Controller's oldest one is closed instead.
struct SessionLease {
    sessions: Sessions,
    controller: [u8; 32],
    sid: u64,
    evicted: Arc<Notify>,
}

impl SessionLease {
    fn register(sessions: &Sessions, controller: [u8; 32], sid: u64, limit: u64) -> Self {
        let evicted = Arc::new(Notify::new());
        let mut map = sessions.lock().expect("sessions mutex poisoned");
        let queue = map.entry(controller).or_default();
        queue.push_back((sid, Arc::clone(&evicted)));
        while queue.len() as u64 > limit {
            if let Some((_, oldest)) = queue.pop_front() {
                oldest.notify_one();
            }
        }
        Self {
            sessions: Arc::clone(sessions),
            controller,
            sid,
            evicted,
        }
    }
}

impl Drop for SessionLease {
    fn drop(&mut self) {
        let mut map = self.sessions.lock().expect("sessions mutex poisoned");
        if let Some(queue) = map.get_mut(&self.controller) {
            queue.retain(|(sid, _)| *sid != self.sid);
            if queue.is_empty() {
                map.remove(&self.controller);
            }
        }
    }
}

struct SessionCloseGuard<'a> {
    runtime: &'a dyn NodeRuntime,
    ctx: CommandContext,
}

impl Drop for SessionCloseGuard<'_> {
    fn drop(&mut self) {
        self.runtime
            .command_handler()
            .session_closed(self.ctx.clone());
    }
}

struct ConnectionHandler {
    runtime: Arc<dyn NodeRuntime>,
    rate_limiter: Arc<IpHandshakeRateLimiter>,
    pairing: Option<Arc<PairingCoordinator>>,
    session_seq: Arc<AtomicU64>,
    idle_timeout_ms: Option<u64>,
    sessions: Sessions,
}

impl ConnectionHandler {
    async fn handle_incoming_tcp(
        &self,
        mut stream: TcpStream,
        peer_addr: SocketAddr,
        slot: HandshakeSlot,
    ) {
        let _ = stream.set_nodelay(true);
        let budget = Duration::from_millis(HANDSHAKE_TIMEOUT_MS);

        let mut preamble_buf = [0u8; 5];
        let preamble = match timeout(budget, stream.read_exact(&mut preamble_buf)).await {
            Ok(Ok(_)) => match Preamble::parse(&preamble_buf) {
                Ok(p) => p,
                Err(err) => {
                    log_handshake_failure(peer_addr.ip(), &format!("invalid preamble: {err}"));
                    self.rate_limiter
                        .record_failure(peer_addr.ip(), boottime_now_ms());
                    return;
                }
            },
            _ => {
                log_handshake_failure(peer_addr.ip(), "preamble read failed or timed out");
                self.rate_limiter
                    .record_failure(peer_addr.ip(), boottime_now_ms());
                return;
            }
        };

        match preamble.pattern {
            HandshakePattern::Ik => {
                let handshake_res = timeout(
                    budget,
                    accept_ik_after_preamble(self.runtime.node(), stream, peer_addr, preamble),
                )
                .await;
                let mut session = match handshake_res {
                    Ok(Ok(session)) => session,
                    Ok(Err(err)) => {
                        log_handshake_failure(peer_addr.ip(), &format!("IK handshake: {err:?}"));
                        self.rate_limiter
                            .record_failure(peer_addr.ip(), boottime_now_ms());
                        return;
                    }
                    Err(_) => {
                        log_handshake_failure(peer_addr.ip(), "IK handshake timed out");
                        self.rate_limiter
                            .record_failure(peer_addr.ip(), boottime_now_ms());
                        return;
                    }
                };
                drop(slot); // authenticated peers no longer count as pending
                let sid = self.session_seq.fetch_add(1, Ordering::Relaxed);
                let idle_timeout_ms = self
                    .idle_timeout_ms
                    .unwrap_or_else(|| self.runtime.node().settings().session_idle_timeout_ms);
                let limit = self.runtime.node().settings().max_sessions_per_controller;
                let lease =
                    SessionLease::register(&self.sessions, *session.peer_node_id(), sid, limit);
                serve_authenticated_ik_session(
                    &mut session,
                    &*self.runtime,
                    sid,
                    idle_timeout_ms,
                    &lease.evicted,
                )
                .await;
            }
            HandshakePattern::Xx | HandshakePattern::XxPsk3 => {
                let Some(coord) = &self.pairing else {
                    log_handshake_failure(peer_addr.ip(), "pairing window not configured");
                    self.rate_limiter
                        .record_failure(peer_addr.ip(), boottime_now_ms());
                    return;
                };
                if coord
                    .handle_incoming_pairing(stream, peer_addr, preamble)
                    .await
                    .is_err()
                {
                    log_handshake_failure(peer_addr.ip(), "pairing handshake failed");
                    self.rate_limiter
                        .record_failure(peer_addr.ip(), boottime_now_ms());
                }
            }
        }
    }
}

fn is_controller_still_active(runtime: &dyn NodeRuntime, source_node_id: &[u8; 32]) -> bool {
    let Some(tdb) = runtime.node().target_db() else {
        return false;
    };
    matches!(
        tdb.get_paired_controller(source_node_id),
        Ok(Some(rec)) if !rec.revoked
    )
}

fn remote_err_frame(
    request_id: Vec<u8>,
    code: pb::ErrorCode,
    message: impl Into<String>,
) -> pb::Frame {
    pb::Frame {
        freshness_token: None,
        body: Some(pb::frame::Body::Error(pb::Error {
            request_id,
            code: code as i32,
            message: message.into(),
        })),
    }
}

async fn maybe_issue_freshness_token(
    runtime: &dyn NodeRuntime,
    ctx: CommandContext,
) -> Option<Vec<u8>> {
    if !runtime.node().mode().has_target() {
        return None;
    }
    runtime
        .command_handler()
        .issue_freshness_token(ctx)
        .await
        .ok()
        .map(|t| t.to_vec())
}

async fn serve_authenticated_ik_session(
    session: &mut IkSession,
    runtime: &dyn NodeRuntime,
    session_id: u64,
    idle_timeout_ms: u64,
    evicted: &Notify,
) {
    let source_node = *session.peer_node_id();
    let ctx = CommandContext {
        peer_uid: None,
        peer_pid: None,
        mode: runtime.node().mode(),
        authenticated_source_node: Some(source_node),
        session_id: Some(session_id),
    };
    let _close_guard = SessionCloseGuard {
        runtime,
        ctx: ctx.clone(),
    };

    let idle_dur = Duration::from_millis(idle_timeout_ms);
    let mut idle_deadline = TokioInstant::now() + idle_dur;

    let mut revocation_tick = tokio::time::interval(REVOCATION_CHECK_INTERVAL);

    loop {
        let frame = tokio::select! {
            _ = evicted.notified() => break,
            _ = revocation_tick.tick() => {
                if !is_controller_still_active(runtime, &source_node) {
                    break;
                }
                continue;
            }
            _ = sleep_until(idle_deadline) => {
                // Idle timeout reached; close on-demand session cleanly to save battery.
                break;
            }
            next_res = session.next_frame() => {
                match next_res {
                    Ok(Some(f)) => f,
                    _ => break,
                }
            }
        };

        // Revoking a Controller immediately terminates live sessions.
        if !is_controller_still_active(runtime, &source_node) {
            break;
        }
        if let Some(tdb) = runtime.node().target_db() {
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
                .unwrap_or(0);
            let _ = tdb.touch_controller_last_seen(&source_node, now_ms);
        }

        // `TokenRefresh` alone does NOT reset the 60-120 s session idle timer.
        let resets_idle = !matches!(frame.body, Some(pb::frame::Body::TokenRefresh(_)));
        let responses = dispatch_remote_target_frame(runtime, ctx.clone(), frame).await;

        if resets_idle {
            idle_deadline = TokioInstant::now() + idle_dur;
        }

        for resp in responses {
            let sent = timeout(
                Duration::from_millis(HANDSHAKE_TIMEOUT_MS),
                session.send_frame(&resp),
            )
            .await;
            if !matches!(sent, Ok(Ok(()))) {
                return;
            }
        }
    }
}

async fn dispatch_remote_target_frame(
    runtime: &dyn NodeRuntime,
    ctx: CommandContext,
    frame: pb::Frame,
) -> Vec<pb::Frame> {
    let self_node_id = *runtime.node().identity().node_id();

    match frame.body {
        Some(pb::frame::Body::Ping(_)) => {
            let freshness_token = maybe_issue_freshness_token(runtime, ctx).await;
            vec![pb::Frame {
                freshness_token,
                body: Some(pb::frame::Body::Pong(pb::Pong {})),
            }]
        }

        Some(pb::frame::Body::Hello(peer_hello)) => {
            if peer_hello.protocol_version != u32::from(PROTOCOL_VERSION) {
                return vec![remote_err_frame(
                    Vec::new(),
                    pb::ErrorCode::UnsupportedVersion,
                    "Unsupported protocol version.",
                )];
            }
            let mode = runtime.node().mode();
            let manifest_hash = match runtime.command_handler().capability_list().await {
                Ok(list) if mode.has_target() => list.encode_with_manifest_hash().1.to_vec(),
                _ => Vec::new(),
            };
            let freshness_token = maybe_issue_freshness_token(runtime, ctx).await;
            let discovery_key = if mode.has_target() {
                runtime
                    .node()
                    .target_db()
                    .and_then(|tdb| tdb.discovery_key().ok())
                    .map(|k| k.to_vec())
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            vec![pb::Frame {
                freshness_token,
                body: Some(pb::frame::Body::Hello(pb::Hello {
                    protocol_version: u32::from(PROTOCOL_VERSION),
                    manifest_hash,
                    controller: mode.has_controller(),
                    target: mode.has_target(),
                    discovery_key,
                })),
            }]
        }

        Some(pb::frame::Body::TokenRefresh(_)) => {
            match runtime.command_handler().issue_freshness_token(ctx).await {
                Ok(tok) => vec![pb::Frame {
                    freshness_token: Some(tok.to_vec()),
                    body: Some(pb::frame::Body::Pong(pb::Pong {})),
                }],
                Err(err) => vec![remote_err_frame(
                    Vec::new(),
                    pb::ErrorCode::Denied,
                    err.to_string(),
                )],
            }
        }

        Some(pb::frame::Body::CapabilityListRequest(_)) => {
            match runtime.command_handler().capability_list().await {
                Ok(list) => vec![pb::Frame {
                    freshness_token: None,
                    body: Some(pb::frame::Body::CapabilityList(list)),
                }],
                Err(err) => vec![remote_err_frame(
                    Vec::new(),
                    pb::ErrorCode::Denied,
                    err.to_string(),
                )],
            }
        }

        Some(pb::frame::Body::PolicyQueryRequest(_)) => {
            let grants = ctx
                .authenticated_source_node
                .as_ref()
                .and_then(|source_id| {
                    runtime
                        .node()
                        .target_db()
                        .and_then(|tdb| tdb.list_controller_grants(Some(source_id)).ok())
                })
                .unwrap_or_default()
                .into_iter()
                .map(|g| pb::PolicyGrantEntry {
                    capability: g.capability,
                    grant: g.policy.as_str().to_owned(),
                })
                .collect();
            let freshness_token = maybe_issue_freshness_token(runtime, ctx).await;
            vec![pb::Frame {
                freshness_token,
                body: Some(pb::frame::Body::PolicyQueryResponse(
                    pb::PolicyQueryResponse { grants },
                )),
            }]
        }

        Some(pb::frame::Body::Command(cmd)) => {
            let req_id = cmd.meta.as_ref().map(|m| m.id.clone()).unwrap_or_default();
            if cmd.capability.starts_with("admin.") {
                return vec![remote_err_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "Admin operations are never accepted over remote transport.",
                )];
            }
            let Some(meta) = cmd.meta.as_ref() else {
                return vec![remote_err_frame(
                    req_id,
                    pb::ErrorCode::InvalidArgs,
                    "Command is missing request metadata.",
                )];
            };
            if meta.protocol_version != u32::from(PROTOCOL_VERSION) {
                return vec![remote_err_frame(
                    req_id,
                    pb::ErrorCode::UnsupportedVersion,
                    "Unsupported protocol version.",
                )];
            }
            if meta.target_node.as_slice() != self_node_id {
                return vec![remote_err_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "Request target does not match this node.",
                )];
            }
            let mut frames = runtime
                .command_handler()
                .handle_command(ctx.clone(), cmd)
                .await;
            attach_reply_freshness_token(runtime, ctx, &mut frames).await;
            frames
        }

        Some(pb::frame::Body::Plan(plan)) => {
            let req_id = plan.meta.as_ref().map(|m| m.id.clone()).unwrap_or_default();
            let Some(meta) = plan.meta.as_ref() else {
                return vec![remote_err_frame(
                    req_id,
                    pb::ErrorCode::InvalidArgs,
                    "Plan is missing request metadata.",
                )];
            };
            if meta.protocol_version != u32::from(PROTOCOL_VERSION) {
                return vec![remote_err_frame(
                    req_id,
                    pb::ErrorCode::UnsupportedVersion,
                    "Unsupported protocol version.",
                )];
            }
            if meta.target_node.as_slice() != self_node_id {
                return vec![remote_err_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "Request target does not match this node.",
                )];
            }
            let mut frames = runtime
                .command_handler()
                .handle_plan(ctx.clone(), plan)
                .await;
            attach_reply_freshness_token(runtime, ctx, &mut frames).await;
            frames
        }

        Some(pb::frame::Body::Cancel(cancel)) => {
            runtime.command_handler().handle_cancel(ctx, cancel).await
        }

        Some(pb::frame::Body::ConfirmationReply(reply)) => {
            let mut frames = runtime
                .command_handler()
                .handle_confirmation_reply(ctx.clone(), reply)
                .await;
            attach_reply_freshness_token(runtime, ctx, &mut frames).await;
            frames
        }

        _ => vec![remote_err_frame(
            Vec::new(),
            pb::ErrorCode::InvalidArgs,
            "Unsupported frame on remote Target session.",
        )],
    }
}

async fn attach_reply_freshness_token(
    runtime: &dyn NodeRuntime,
    ctx: CommandContext,
    frames: &mut [pb::Frame],
) {
    if let Some(last) = frames.last_mut()
        && last.freshness_token.is_none()
        && matches!(
            last.body,
            Some(pb::frame::Body::Result(_) | pb::frame::Body::ConfirmationRequest(_))
        )
    {
        last.freshness_token = maybe_issue_freshness_token(runtime, ctx).await;
    }
}
