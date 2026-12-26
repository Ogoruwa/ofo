//! Target LAN TCP listener (`Noise_IK` responder, per-IP rate limiting, silent drop on
//! unauthenticated/replayed handshakes, and live revocation checks).

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use ofo_proto::{HandshakePattern, PROTOCOL_VERSION, Preamble, pb};
use tokio::io::AsyncReadExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::time::{Instant as TokioInstant, sleep_until, timeout};

use crate::clock::{DEFAULT_SESSION_IDLE_TIMEOUT_MS, boottime_now_ms};
use crate::runtime::{CommandContext, NodeRuntime};
use crate::transport::config::{
    BoundPortInfo, HANDSHAKE_TIMEOUT_MS, IpHandshakeRateLimiter, bind_target_tcp_listener,
};
use crate::transport::discovery::resolve_advertisable_lan_addrs;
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
    idle_timeout_ms: u64,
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
            idle_timeout_ms: DEFAULT_SESSION_IDLE_TIMEOUT_MS,
        })
    }

    /// Attaches a single-flight, mode-locked [`PairingCoordinator`] to handle `Xx` / `XxPsk3` attempts.
    pub fn with_pairing_coordinator(mut self, pairing: Arc<PairingCoordinator>) -> Self {
        pairing.set_lan_addrs(resolve_advertisable_lan_addrs(self.bound.local_addr));
        self.pairing = Some(pairing);
        self
    }

    /// Overrides the default per-IP failed handshake rate limiter.
    pub fn with_rate_limiter(mut self, rate_limiter: Arc<IpHandshakeRateLimiter>) -> Self {
        self.rate_limiter = rate_limiter;
        self
    }

    /// Overrides the on-demand session inactivity timeout (defaults to `90_000` ms).
    pub fn with_idle_timeout_ms(mut self, idle_timeout_ms: u64) -> Self {
        self.idle_timeout_ms = idle_timeout_ms.max(1);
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
        loop {
            tokio::select! {
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
                accept_res = self.listener.accept() => {
                    let (stream, peer_addr) = accept_res?;
                    if self.rate_limiter.is_blocked(peer_addr.ip(), boottime_now_ms()) {
                        // Silent drop with zero error payload when rate-limited.
                        drop(stream);
                        continue;
                    }
                    let runtime = Arc::clone(&self.runtime);
                    let limiter = Arc::clone(&self.rate_limiter);
                    let pairing = self.pairing.clone();
                    let session_seq = Arc::clone(&self.next_session_id);
                    let idle_ms = self.idle_timeout_ms;
                    tokio::spawn(async move {
                        handle_incoming_tcp(
                            stream,
                            peer_addr,
                            runtime,
                            limiter,
                            pairing,
                            session_seq,
                            idle_ms,
                        )
                        .await;
                    });
                }
            }
        }
        Ok(())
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

async fn handle_incoming_tcp(
    mut stream: TcpStream,
    peer_addr: SocketAddr,
    runtime: Arc<dyn NodeRuntime>,
    rate_limiter: Arc<IpHandshakeRateLimiter>,
    pairing: Option<Arc<PairingCoordinator>>,
    session_seq: Arc<AtomicU64>,
    idle_timeout_ms: u64,
) {
    let _ = stream.set_nodelay(true);
    let budget = Duration::from_millis(HANDSHAKE_TIMEOUT_MS);

    let mut preamble_buf = [0u8; 5];
    let preamble = match timeout(budget, stream.read_exact(&mut preamble_buf)).await {
        Ok(Ok(_)) => match Preamble::parse(&preamble_buf) {
            Ok(p) => p,
            Err(_) => {
                rate_limiter.record_failure(peer_addr.ip(), boottime_now_ms());
                return;
            }
        },
        _ => {
            rate_limiter.record_failure(peer_addr.ip(), boottime_now_ms());
            return;
        }
    };

    match preamble.pattern {
        HandshakePattern::Ik => {
            let handshake_res = timeout(
                budget,
                accept_ik_after_preamble(runtime.node(), stream, peer_addr, preamble),
            )
            .await;
            let mut session = match handshake_res {
                Ok(Ok(session)) => session,
                _ => {
                    rate_limiter.record_failure(peer_addr.ip(), boottime_now_ms());
                    return;
                }
            };
            let sid = session_seq.fetch_add(1, Ordering::Relaxed);
            serve_authenticated_ik_session(&mut session, &*runtime, sid, idle_timeout_ms).await;
        }
        HandshakePattern::Xx | HandshakePattern::XxPsk3 => {
            let Some(coord) = pairing else {
                rate_limiter.record_failure(peer_addr.ip(), boottime_now_ms());
                return;
            };
            if coord
                .handle_incoming_pairing(stream, peer_addr, preamble)
                .await
                .is_err()
            {
                rate_limiter.record_failure(peer_addr.ip(), boottime_now_ms());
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

    loop {
        let frame = tokio::select! {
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

        // `TokenRefresh` alone does NOT reset the 60-120 s session idle timer.
        let resets_idle = !matches!(frame.body, Some(pb::frame::Body::TokenRefresh(_)));
        let responses = dispatch_remote_target_frame(runtime, ctx.clone(), frame).await;

        if resets_idle {
            idle_deadline = TokioInstant::now() + idle_dur;
        }

        for resp in responses {
            if session.send_frame(&resp).await.is_err() {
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
            vec![pb::Frame {
                freshness_token,
                body: Some(pb::frame::Body::Hello(pb::Hello {
                    protocol_version: u32::from(PROTOCOL_VERSION),
                    manifest_hash,
                    controller: mode.has_controller(),
                    target: mode.has_target(),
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
