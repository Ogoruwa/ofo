//! On-demand Controller transport session (`Hello` + `manifest_hash` sync, sleep-counting
//! `freshness_token` tracking with proactive 20 s refresh, selective `15–20 s` keepalives,
//! zero stale-token auto-retry, mid-approval reconnect, and half-open parallel `control.kill`).

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use ofo_proto::{PROTOCOL_VERSION, ProstMessage, ProtoError, pb};
use tokio::time::{Instant as TokioInstant, sleep_until, timeout};

use crate::clock::{
    BoottimeClockSource, ClockSource, DEFAULT_KEEPALIVE_INTERVAL_MS, DEFAULT_KILL_ACK_TIMEOUT_MS,
    DEFAULT_SESSION_IDLE_TIMEOUT_MS, FRESHNESS_TOKEN_REFRESH_MS,
};
use crate::runtime::OfoNode;
use crate::settings::NodeSettings;
use crate::transport::config::HANDSHAKE_TIMEOUT_MS;
use crate::transport::error::TransportError;
use crate::transport::ik::{IkSession, connect_ik};

/// Configuration for [`ControllerSession`] timers and thresholds.
#[derive(Debug, Clone, Copy)]
pub struct ControllerSessionConfig {
    /// On-demand session inactivity timeout (`60–120 s`; defaults to `90_000` ms).
    pub idle_timeout_ms: u64,
    /// Selective keepalive interval while an Action or challenge is active (`15–20 s`; defaults to `15_000` ms).
    pub keepalive_interval_ms: u64,
    /// Sleep-counting age threshold triggering proactive `TokenRefresh` (`20_000` ms).
    pub token_refresh_threshold_ms: u64,
    /// Half-open socket ACK timeout before `control.kill` opens a parallel `Noise_IK` session (`1_000` ms).
    pub kill_ack_timeout_ms: u64,
}

impl Default for ControllerSessionConfig {
    fn default() -> Self {
        Self {
            idle_timeout_ms: DEFAULT_SESSION_IDLE_TIMEOUT_MS,
            keepalive_interval_ms: DEFAULT_KEEPALIVE_INTERVAL_MS,
            token_refresh_threshold_ms: FRESHNESS_TOKEN_REFRESH_MS,
            kill_ack_timeout_ms: DEFAULT_KILL_ACK_TIMEOUT_MS,
        }
    }
}

impl ControllerSessionConfig {
    pub fn from_settings(settings: &NodeSettings) -> Self {
        Self {
            idle_timeout_ms: settings.session_idle_timeout_ms,
            keepalive_interval_ms: settings.keepalive_interval_ms,
            kill_ack_timeout_ms: settings.kill_ack_timeout_ms,
            ..Self::default()
        }
    }
}

/// Active `Noise_IK` Controller-to-Target session managing `Hello` manifest sync,
/// session-bound `freshness_token`s, and selective keepalives.
pub struct ControllerSession {
    ik: IkSession,
    config: ControllerSessionConfig,
    clock: Arc<dyn ClockSource>,
    peer_hello: pb::Hello,
    manifest_hash: Option<[u8; 32]>,
    token_state: Option<([u8; 16], u64)>,
    refresh_count: u64,
}

impl std::fmt::Debug for ControllerSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ControllerSession")
            .field("peer_node_id", self.ik.peer_node_id())
            .field("remote_addr", &self.ik.remote_addr())
            .field("manifest_hash", &self.manifest_hash)
            .field("has_token", &self.token_state.is_some())
            .field("refresh_count", &self.refresh_count)
            .finish()
    }
}

impl ControllerSession {
    /// Connects to `addr` over `Noise_IK`, completes `Hello`, captures the initial session-bound
    /// `freshness_token`, and fetches `CapabilityList` *only* if the Target's `manifest_hash`
    /// differs from `cached_manifest_hash`.
    pub async fn open(
        node: &OfoNode,
        peer_node_id: &[u8; 32],
        addr: SocketAddr,
        cached_manifest_hash: Option<[u8; 32]>,
    ) -> Result<(Self, Option<pb::CapabilityList>), TransportError> {
        Self::open_with(
            node,
            peer_node_id,
            addr,
            cached_manifest_hash,
            ControllerSessionConfig::from_settings(&node.settings()),
            Arc::new(BoottimeClockSource),
        )
        .await
    }

    /// Connects with custom [`ControllerSessionConfig`] and injectable [`ClockSource`].
    pub async fn open_with(
        node: &OfoNode,
        peer_node_id: &[u8; 32],
        addr: SocketAddr,
        cached_manifest_hash: Option<[u8; 32]>,
        config: ControllerSessionConfig,
        clock: Arc<dyn ClockSource>,
    ) -> Result<(Self, Option<pb::CapabilityList>), TransportError> {
        let ik = connect_ik(node, peer_node_id, addr).await?;
        Self::open_over_ik(node, ik, cached_manifest_hash, config, clock).await
    }

    /// Completes `Hello` manifest sync and captures the initial `freshness_token` over an
    /// already-authenticated [`IkSession`].
    pub async fn open_over_ik(
        node: &OfoNode,
        mut ik: IkSession,
        cached_manifest_hash: Option<[u8; 32]>,
        config: ControllerSessionConfig,
        clock: Arc<dyn ClockSource>,
    ) -> Result<(Self, Option<pb::CapabilityList>), TransportError> {
        let addr = ik.remote_addr();

        let local_hello = pb::Frame {
            freshness_token: None,
            body: Some(pb::frame::Body::Hello(pb::Hello {
                protocol_version: u32::from(PROTOCOL_VERSION),
                manifest_hash: Vec::new(),
                controller: node.mode().has_controller(),
                target: node.mode().has_target(),
                discovery_key: Vec::new(),
            })),
        };
        ik.send_frame(&local_hello).await?;

        let io_budget = Duration::from_millis(HANDSHAKE_TIMEOUT_MS);
        let reply_frame = timeout(io_budget, ik.next_frame())
            .await
            .map_err(|_| TransportError::HandshakeDroppedOrTimeout { addr })??
            .ok_or(TransportError::HandshakeDroppedOrTimeout { addr })?;

        let token_state = extract_token_state(&reply_frame, clock.now_ms());

        let mut peer_hello = match reply_frame.body {
            Some(pb::frame::Body::Hello(h)) => h,
            Some(pb::frame::Body::Error(e))
                if e.code == pb::ErrorCode::UnsupportedVersion as i32 =>
            {
                return Err(TransportError::Protocol(ProtoError::UnsupportedVersion(0)));
            }
            _ => {
                return Err(TransportError::Io(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "expected Hello reply on new Noise_IK session",
                )));
            }
        };

        if peer_hello.protocol_version != u32::from(PROTOCOL_VERSION) {
            let ver = u8::try_from(peer_hello.protocol_version).unwrap_or(u8::MAX);
            return Err(TransportError::Protocol(ProtoError::UnsupportedVersion(
                ver,
            )));
        }
        if let Some(cdb) = node.controller_db() {
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
                .unwrap_or(0);
            let _ = cdb.touch_peer_last_seen(ik.peer_node_id(), now_ms);
            // Strictly validate optional Target `discovery_key`: ignore malformed lengths
            // rather than overwriting an existing good key. Copy into `Zeroizing` and wipe
            // the transient `Vec<u8>` on `peer_hello`.
            if let Ok(raw_key) = <[u8; 32]>::try_from(peer_hello.discovery_key.as_slice()) {
                let key = zeroize::Zeroizing::new(raw_key);
                let _ = cdb.set_peer_discovery_key(ik.peer_node_id(), &key);
            }
            zeroize::Zeroize::zeroize(&mut peer_hello.discovery_key);
        }

        let manifest_hash = if peer_hello.manifest_hash.is_empty() {
            None
        } else {
            let arr: [u8; 32] = peer_hello
                .manifest_hash
                .as_slice()
                .try_into()
                .map_err(|_| {
                    TransportError::Io(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "Target Hello manifest_hash must be 32 bytes",
                    ))
                })?;
            Some(arr)
        };

        let mut sess = Self {
            ik,
            config,
            clock,
            peer_hello,
            manifest_hash,
            token_state,
            refresh_count: 0,
        };

        // Fetch CapabilityList ONLY when Target advertises a manifest_hash that differs from cache.
        let fetched_manifest = match manifest_hash {
            Some(remote_hash) if cached_manifest_hash != Some(remote_hash) => {
                sess.ik
                    .send_frame(&pb::Frame {
                        freshness_token: None,
                        body: Some(pb::frame::Body::CapabilityListRequest(
                            pb::CapabilityListRequest {},
                        )),
                    })
                    .await?;
                let list_frame = timeout(io_budget, sess.ik.next_frame())
                    .await
                    .map_err(|_| TransportError::HandshakeDroppedOrTimeout { addr })??
                    .ok_or(TransportError::HandshakeDroppedOrTimeout { addr })?;
                sess.absorb_frame_token(&list_frame);
                let Some(pb::frame::Body::CapabilityList(list)) = list_frame.body else {
                    return Err(TransportError::Io(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "expected CapabilityList reply from Target",
                    )));
                };
                let (encoded, computed_hash) = list.encode_with_manifest_hash();
                if computed_hash != remote_hash {
                    return Err(TransportError::Io(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "CapabilityList hash did not match Target Hello manifest_hash",
                    )));
                }
                if let Some(cdb) = node.controller_db() {
                    let _ =
                        cdb.set_peer_capabilities(sess.ik.peer_node_id(), &computed_hash, &encoded);
                }
                Some(list)
            }
            _ => None,
        };

        Ok((sess, fetched_manifest))
    }

    pub const fn peer_hello(&self) -> &pb::Hello {
        &self.peer_hello
    }

    pub const fn manifest_hash(&self) -> Option<[u8; 32]> {
        self.manifest_hash
    }

    pub fn current_freshness_token(&self) -> Option<[u8; 16]> {
        self.token_state.map(|(t, _)| t)
    }

    pub const fn refresh_count(&self) -> u64 {
        self.refresh_count
    }

    pub const fn ik_session(&self) -> &IkSession {
        &self.ik
    }

    pub fn ik_session_mut(&mut self) -> &mut IkSession {
        &mut self.ik
    }

    fn absorb_frame_token(&mut self, frame: &pb::Frame) {
        if let Some(state) = extract_token_state(frame, self.clock.now_ms()) {
            self.token_state = Some(state);
        }
    }

    /// Requests an explicit `TokenRefresh` from the Target and updates the session token.
    pub async fn refresh_token(&mut self) -> Result<[u8; 16], TransportError> {
        let addr = self.ik.remote_addr();
        self.ik
            .send_frame(&pb::Frame {
                freshness_token: None,
                body: Some(pb::frame::Body::TokenRefresh(pb::TokenRefresh {})),
            })
            .await?;

        let frame = timeout(
            Duration::from_millis(HANDSHAKE_TIMEOUT_MS),
            self.ik.next_frame(),
        )
        .await
        .map_err(|_| TransportError::HandshakeDroppedOrTimeout { addr })??
        .ok_or(TransportError::HandshakeDroppedOrTimeout { addr })?;

        if let Some(pb::frame::Body::Error(e)) = &frame.body {
            return Err(TransportError::Io(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("token refresh refused: {}", e.message),
            )));
        }

        let Some(new_state) = extract_token_state(&frame, self.clock.now_ms()) else {
            return Err(TransportError::Io(io::Error::new(
                io::ErrorKind::InvalidData,
                "Target TokenRefresh reply did not include a 16-byte freshness_token",
            )));
        };
        self.token_state = Some(new_state);
        self.refresh_count = self.refresh_count.saturating_add(1);
        Ok(new_state.0)
    }

    /// Ensures the session holds a `freshness_token` younger than `token_refresh_threshold_ms` (`20 s`)
    /// measured on the sleep-counting clock, refreshing proactively if needed.
    pub async fn ensure_fresh_token(&mut self) -> Result<[u8; 16], TransportError> {
        let now = self.clock.now_ms();
        if let Some((tok, issued_at)) = self.token_state
            && now.saturating_sub(issued_at) < self.config.token_refresh_threshold_ms
        {
            return Ok(tok);
        }
        self.refresh_token().await
    }

    /// Dispatches a `Command` with proactive 20 s token refresh (exempting `control.kill`),
    /// selective `15–20 s` keepalives while awaiting completion, and **zero** automatic retry on
    /// `ERROR_CODE_STALE_TOKEN`.
    pub async fn send_command(
        &mut self,
        mut cmd: pb::Command,
    ) -> Result<pb::Frame, TransportError> {
        if cmd.capability != "control.kill" {
            let tok = self.ensure_fresh_token().await?;
            if let Some(meta) = cmd.meta.as_mut() {
                meta.freshness_token = tok.to_vec();
            }
        }
        self.send_raw_command_without_refresh(cmd).await
    }

    /// Sends `cmd` verbatim without modifying `meta.freshness_token` and awaits the Target's
    /// terminal response with selective keepalives (never auto-retrying `ERROR_CODE_STALE_TOKEN`).
    pub async fn send_raw_command_without_refresh(
        &mut self,
        cmd: pb::Command,
    ) -> Result<pb::Frame, TransportError> {
        self.ik
            .send_frame(&pb::Frame {
                freshness_token: None,
                body: Some(pb::frame::Body::Command(cmd)),
            })
            .await?;
        self.await_terminal_reply_with_keepalive().await
    }

    /// Dispatches a single-Target `Plan` with proactive 20 s token refresh, selective keepalives,
    /// and **zero** automatic retry on `ERROR_CODE_STALE_TOKEN`.
    pub async fn send_plan(&mut self, mut plan: pb::Plan) -> Result<pb::Frame, TransportError> {
        let tok = self.ensure_fresh_token().await?;
        if let Some(meta) = plan.meta.as_mut() {
            meta.freshness_token = tok.to_vec();
        }
        self.ik
            .send_frame(&pb::Frame {
                freshness_token: None,
                body: Some(pb::frame::Body::Plan(plan)),
            })
            .await?;
        self.await_terminal_reply_with_keepalive().await
    }

    /// Dispatches `Cancel` (exempt from `freshness_token` age checks inside an authenticated session).
    pub async fn send_cancel(&mut self, cancel: pb::Cancel) -> Result<pb::Frame, TransportError> {
        self.ik
            .send_frame(&pb::Frame {
                freshness_token: None,
                body: Some(pb::frame::Body::Cancel(cancel)),
            })
            .await?;
        self.await_terminal_reply_with_keepalive().await
    }

    /// Dispatches `ConfirmationReply` (carries **no** `freshness_token`; works seamlessly across
    /// 1-RTT `Noise_IK` reconnects within the challenge's 60 s sleep-counting TTL).
    pub async fn send_confirmation_reply(
        &mut self,
        reply: pb::ConfirmationReply,
    ) -> Result<pb::Frame, TransportError> {
        self.ik
            .send_frame(&pb::Frame {
                freshness_token: None,
                body: Some(pb::frame::Body::ConfirmationReply(reply)),
            })
            .await?;
        self.await_terminal_reply_with_keepalive().await
    }

    /// Queries the authenticated Target for ONLY this Controller's own granted capabilities.
    pub async fn query_grants(&mut self) -> Result<Vec<pb::PolicyGrantEntry>, TransportError> {
        let addr = self.ik.remote_addr();
        self.ik
            .send_frame(&pb::Frame {
                freshness_token: None,
                body: Some(pb::frame::Body::PolicyQueryRequest(
                    pb::PolicyQueryRequest {},
                )),
            })
            .await?;
        let reply = timeout(
            Duration::from_millis(self.config.keepalive_interval_ms.max(2_000)),
            self.ik.next_frame(),
        )
        .await
        .map_err(|_| TransportError::HandshakeDroppedOrTimeout { addr })??
        .ok_or(TransportError::HandshakeDroppedOrTimeout { addr })?;
        self.absorb_frame_token(&reply);
        match reply.body {
            Some(pb::frame::Body::PolicyQueryResponse(resp)) => Ok(resp.grants),
            Some(pb::frame::Body::Error(err)) => Err(TransportError::Io(io::Error::new(
                io::ErrorKind::PermissionDenied,
                err.message,
            ))),
            _ => Err(TransportError::Io(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected frame in response to PolicyQueryRequest",
            ))),
        }
    }

    /// Sends one application keepalive (`Ping`) and expects `Pong`, refreshing any attached token.
    pub async fn send_keepalive(&mut self) -> Result<(), TransportError> {
        let addr = self.ik.remote_addr();
        self.ik
            .send_frame(&pb::Frame {
                freshness_token: None,
                body: Some(pb::frame::Body::Ping(pb::Ping {})),
            })
            .await?;
        let reply = timeout(
            Duration::from_millis(self.config.keepalive_interval_ms.max(1_000)),
            self.ik.next_frame(),
        )
        .await
        .map_err(|_| TransportError::HandshakeDroppedOrTimeout { addr })??
        .ok_or(TransportError::HandshakeDroppedOrTimeout { addr })?;
        self.absorb_frame_token(&reply);
        match reply.body {
            Some(pb::frame::Body::Pong(_)) => Ok(()),
            _ => Err(TransportError::Io(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected frame in response to Ping keepalive",
            ))),
        }
    }

    /// Awaits a terminal reply (`Result`, `ConfirmationRequest`, or `Error`) while running
    /// selective `15–20 s` `Ping`/`Pong` keepalives so half-open Wi-Fi sockets fail fast.
    async fn await_terminal_reply_with_keepalive(&mut self) -> Result<pb::Frame, TransportError> {
        let addr = self.ik.remote_addr();
        let ka_dur = Duration::from_millis(self.config.keepalive_interval_ms.max(50));
        let mut next_ka = TokioInstant::now() + ka_dur;
        let mut awaiting_pong = false;

        loop {
            tokio::select! {
                _ = sleep_until(next_ka) => {
                    if awaiting_pong {
                        // Previous keepalive received no Pong within an entire interval -> half-open socket.
                        return Err(TransportError::HandshakeDroppedOrTimeout { addr });
                    }
                    self.ik
                        .send_frame(&pb::Frame {
                            freshness_token: None,
                            body: Some(pb::frame::Body::Ping(pb::Ping {})),
                        })
                        .await?;
                    awaiting_pong = true;
                    next_ka = TokioInstant::now() + ka_dur;
                }
                next_res = self.ik.next_frame() => {
                    let frame = next_res?.ok_or(TransportError::HandshakeDroppedOrTimeout { addr })?;
                    self.absorb_frame_token(&frame);
                    awaiting_pong = false;
                    next_ka = TokioInstant::now() + ka_dur;

                    match &frame.body {
                        Some(pb::frame::Body::Pong(_) | pb::frame::Body::Progress(_)) => {
                            continue;
                        }
                        Some(
                            pb::frame::Body::Result(_)
                            | pb::frame::Body::ConfirmationRequest(_)
                            | pb::frame::Body::Error(_),
                        ) => {
                            // Never auto-retry ERROR_CODE_STALE_TOKEN; return verbatim.
                            return Ok(frame);
                        }
                        _ => {
                            return Err(TransportError::Io(io::Error::new(
                                io::ErrorKind::InvalidData,
                                "unexpected frame while awaiting Target response",
                            )));
                        }
                    }
                }
            }
        }
    }
}

/// Returns the locally cached 32-byte BLAKE3 capability `manifest_hash` for an active Peer.
pub fn cached_peer_manifest_hash(node: &OfoNode, peer_node_id: &[u8; 32]) -> Option<[u8; 32]> {
    node.controller_db()
        .and_then(|cdb| cdb.peer_manifest_hash(peer_node_id).ok().flatten())
}

/// Decodes and returns the cached `pb::CapabilityList` for an active Peer from `controller.db`.
pub fn cached_peer_capabilities(
    node: &OfoNode,
    peer_node_id: &[u8; 32],
) -> Option<pb::CapabilityList> {
    let (_, bytes) = node
        .controller_db()?
        .peer_capabilities(peer_node_id)
        .ok()
        .flatten()?;
    pb::CapabilityList::decode(bytes.as_slice()).ok()
}

/// Invalidates a Peer's cached capability manifest if the Target replied with
/// `ERROR_CODE_UNKNOWN_CAPABILITY`. Never retries the command.
pub fn clear_peer_capabilities_if_unknown(
    node: &OfoNode,
    peer_node_id: &[u8; 32],
    reply: &pb::Frame,
) {
    if matches!(
        reply.body.as_ref(),
        Some(pb::frame::Body::Error(err))
            if err.code == pb::ErrorCode::UnknownCapability as i32
    ) && let Some(cdb) = node.controller_db()
    {
        let _ = cdb.clear_peer_capabilities(peer_node_id);
    }
}

/// Persists a Peer's grant list into `controller.db` for **UI-only** offline display.
///
/// Never used to gate, deny, or short-circuit commands — the Target is always the sole authority.
pub fn cache_peer_grants(node: &OfoNode, peer_node_id: &[u8; 32], grants: &[pb::PolicyGrantEntry]) {
    if let Some(cdb) = node.controller_db() {
        let encoded = pb::PolicyQueryResponse {
            grants: grants.to_vec(),
        }
        .encode_to_vec();
        let _ = cdb.set_peer_grants_cache(peer_node_id, &encoded);
    }
}

/// Reads the **UI-only** cached grant list for a Peer from `controller.db`, if present and valid.
pub fn cached_peer_grants(
    node: &OfoNode,
    peer_node_id: &[u8; 32],
) -> Option<Vec<pb::PolicyGrantEntry>> {
    let bytes = node
        .controller_db()?
        .peer_grants_cache(peer_node_id)
        .ok()
        .flatten()?;
    pb::PolicyQueryResponse::decode(bytes.as_slice())
        .ok()
        .map(|resp| resp.grants)
}

fn extract_token_state(frame: &pb::Frame, now_ms: u64) -> Option<([u8; 16], u64)> {
    let bytes = frame.freshness_token.as_deref()?;
    let tok: [u8; 16] = bytes.try_into().ok()?;
    Some((tok, now_ms))
}

/// Dispatches Tier 9 `control.kill` on `primary_session`. If no ACK arrives within `ack_timeout`
/// (`~1 s` on a half-open Wi-Fi socket), keeps the primary attempt open AND opens a fresh
/// `Noise_IK` session to `fallback_addr` in parallel, returning whichever succeeds first.
pub async fn dispatch_kill_resilient(
    primary_session: &mut ControllerSession,
    node: &OfoNode,
    peer_node_id: &[u8; 32],
    fallback_addr: SocketAddr,
    kill_cmd: pb::Command,
    ack_timeout: Duration,
) -> Result<pb::Frame, TransportError> {
    let kill_frame = pb::Frame {
        freshness_token: None,
        body: Some(pb::frame::Body::Command(kill_cmd.clone())),
    };
    // The send is part of the raced future: a dead or stalled socket must not block the fallback.
    let mut primary_wait = Box::pin(async {
        match primary_session.ik.send_frame(&kill_frame).await {
            Ok(()) => primary_session.await_terminal_reply_with_keepalive().await,
            Err(err) => Err(err),
        }
    });
    tokio::select! {
        res = &mut primary_wait => {
            if let Ok(frame) = res {
                return Ok(frame);
            }
            // Primary socket failed before timeout; immediately run fresh Noise_IK kill.
            send_kill_over_fresh_ik(node, peer_node_id, fallback_addr, kill_cmd).await
        }
        _ = tokio::time::sleep(ack_timeout) => {
            // Primary socket stalled (half-open): leave `primary_wait` open while racing a fresh session.
            let mut secondary = Box::pin(send_kill_over_fresh_ik(
                node,
                peer_node_id,
                fallback_addr,
                kill_cmd,
            ));
            tokio::select! {
                res1 = &mut primary_wait => match res1 {
                    Ok(frame) => Ok(frame),
                    Err(_) => secondary.await,
                },
                res2 = &mut secondary => match res2 {
                    Ok(frame) => Ok(frame),
                    Err(_) => primary_wait.await,
                },
            }
        }
    }
}

async fn send_kill_over_fresh_ik(
    node: &OfoNode,
    peer_node_id: &[u8; 32],
    addr: SocketAddr,
    kill_cmd: pb::Command,
) -> Result<pb::Frame, TransportError> {
    let mut ik = connect_ik(node, peer_node_id, addr).await?;
    ik.send_frame(&pb::Frame {
        freshness_token: None,
        body: Some(pb::frame::Body::Command(kill_cmd)),
    })
    .await?;
    timeout(Duration::from_millis(HANDSHAKE_TIMEOUT_MS), async {
        while let Some(frame) = ik.next_frame().await? {
            if matches!(
                frame.body,
                Some(pb::frame::Body::Result(_) | pb::frame::Body::Error(_))
            ) {
                return Ok(frame);
            }
        }
        Err(TransportError::HandshakeDroppedOrTimeout { addr })
    })
    .await
    .map_err(|_| TransportError::HandshakeDroppedOrTimeout { addr })?
}
