//! `ofod`: desktop daemon wrapping `libofo_node` and `ofo-target::TargetEngine`
//! over split `0600` local IPC sockets.

use std::collections::{HashMap, HashSet, VecDeque};
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};

use clap::{Parser, ValueEnum};
use libofo_node::{
    ADMIN_SOCK_NAME, AdminServer, BoottimeClockSource, BoxFuture, CONTROL_SOCK_NAME,
    CommandContext, ControlServer, ControllerSessionConfig, DiscoveryObserver, DiscoveryStatus,
    GrantPolicy, HappyEyeballsConfig, LocalCommandHandler, MdnsAdvertiser, MdnsBrowser,
    NegativeEndpointCache, NodeError, NodeMode, NodeRuntime, OfoNode, OfoNodeRuntime,
    PairingCoordinator, PolkitLocalAuth, SameUidLocalAuth, TargetTcpListener, TransportError,
    Visibility, WarmDiscoveryCache, boottime_now_ms, open_session_happy_eyeballs,
};
use ofo_catalog::{CapabilityId, Tier};
use ofo_proto::pb;
use ofo_target::{
    AdapterRegistry, AllowlistConfig, ControllerGrant, DefaultPolkitChecker, ProcessExecutor,
    TargetEngine, TargetPolicy, TargetResponse,
};
use tokio::sync::watch;

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ModeArg {
    Controller,
    Target,
    Dual,
}

impl From<ModeArg> for NodeMode {
    fn from(m: ModeArg) -> Self {
        match m {
            ModeArg::Controller => Self::Controller,
            ModeArg::Target => Self::Target,
            ModeArg::Dual => Self::Dual,
        }
    }
}

#[derive(Debug, Parser)]
#[command(name = "ofod", about = "Ofo local node daemon")]
struct Args {
    /// Directory containing node identity, SQLite databases, and IPC sockets.
    #[arg(long)]
    data_dir: Option<PathBuf>,

    /// Node role mode enforcing strict subsystem isolation.
    #[arg(long, value_enum, default_value = "dual")]
    mode: ModeArg,

    /// Run in the foreground (default behavior; kept for systemd/service units).
    #[arg(long)]
    foreground: bool,

    /// Allow same-UID local IPC without an interactive OS polkit prompt (development/testing only).
    #[arg(long)]
    dev_same_uid_auth: bool,

    /// IP address for Target LAN listener (`target` / `dual` modes only).
    #[arg(long, default_value_t = IpAddr::V4(Ipv4Addr::UNSPECIFIED))]
    bind_ip: IpAddr,

    /// Optional TCP port override for Target LAN listener (`target` / `dual` modes only; defaults to 15615 with fallback).
    #[arg(long)]
    port: Option<u16>,
}

const MAX_TRACKED_REMOTE_CORRELATIONS: usize = 64;

#[derive(Default)]
struct BoundedPeerMap {
    map: HashMap<Vec<u8>, [u8; 32]>,
    order: VecDeque<Vec<u8>>,
}

impl BoundedPeerMap {
    fn insert(&mut self, key: Vec<u8>, peer_id: [u8; 32]) {
        if !self.map.contains_key(&key) {
            while self.map.len() >= MAX_TRACKED_REMOTE_CORRELATIONS {
                if let Some(oldest) = self.order.pop_front() {
                    self.map.remove(&oldest);
                } else {
                    break;
                }
            }
            self.order.push_back(key.clone());
        }
        self.map.insert(key, peer_id);
    }

    fn remove(&mut self, key: &[u8]) -> Option<[u8; 32]> {
        self.map.remove(key)
    }

    fn get(&self, key: &[u8]) -> Option<[u8; 32]> {
        self.map.get(key).copied()
    }
}

struct OfodCommandHandler {
    node: Arc<OfoNode>,
    engine: Option<Arc<TargetEngine>>,
    warm_cache: Option<Arc<WarmDiscoveryCache>>,
    negative_cache: Option<Arc<NegativeEndpointCache>>,
    pending_remote_challenges: Mutex<BoundedPeerMap>,
    recent_remote_requests: Mutex<BoundedPeerMap>,
}

impl OfodCommandHandler {
    fn new(
        node: Arc<OfoNode>,
        engine: Option<Arc<TargetEngine>>,
        warm_cache: Option<Arc<WarmDiscoveryCache>>,
        negative_cache: Option<Arc<NegativeEndpointCache>>,
    ) -> Self {
        Self {
            node,
            engine,
            warm_cache,
            negative_cache,
            pending_remote_challenges: Mutex::new(BoundedPeerMap::default()),
            recent_remote_requests: Mutex::new(BoundedPeerMap::default()),
        }
    }

    fn actor_node_id(&self, ctx: &CommandContext) -> [u8; 32] {
        ctx.authenticated_source_node
            .unwrap_or(*self.node.identity().node_id())
    }

    /// Synchronizes `target.db` kill-latch and active (non-revoked) per-Controller grants into `TargetEngine::policy()`.
    fn sync_policy_from_db(&self) {
        let Some(engine) = &self.engine else {
            return;
        };
        let Some(target_db) = self.node.target_db() else {
            return;
        };

        let mut fresh_policy = TargetPolicy::new();
        if let Ok(state) = target_db.node_state() {
            fresh_policy.set_remote_control_killed(state.killed);
        }

        let active_controllers: HashSet<[u8; 32]> = target_db
            .list_paired_controllers(false)
            .map(|list| list.into_iter().map(|c| c.controller_node_id).collect())
            .unwrap_or_default();

        let self_id = *self.node.identity().node_id();
        let mut per_controller: HashMap<[u8; 32], ControllerGrant> = HashMap::new();

        if let Ok(records) = target_db.list_controller_grants(None) {
            for rec in records {
                if rec.policy == GrantPolicy::Off {
                    continue;
                }
                if rec.controller_node_id != self_id
                    && !active_controllers.contains(&rec.controller_node_id)
                {
                    continue;
                }
                let Some(cap_id) = CapabilityId::parse(&rec.capability) else {
                    continue;
                };
                let entry = per_controller
                    .entry(rec.controller_node_id)
                    .or_insert_with(|| ControllerGrant {
                        max_tier: Tier::Read,
                        allowed_capabilities: HashSet::new(),
                        allow_kill: false,
                    });
                if cap_id == CapabilityId::ControlKill {
                    entry.allow_kill = true;
                } else {
                    let cap_tier = cap_id.def().tier;
                    if cap_tier > entry.max_tier {
                        entry.max_tier = cap_tier;
                    }
                    entry.allowed_capabilities.insert(cap_id);
                }
            }
        }

        per_controller
            .entry(self_id)
            .or_insert_with(default_self_grant);
        for (cid, grant) in per_controller {
            fresh_policy.set_grant(cid, grant);
        }

        *engine.policy().lock().expect("policy mutex poisoned") = fresh_policy;
    }

    fn audit_outcome(
        &self,
        actor_node_id: [u8; 32],
        capability: &str,
        status_code: u32,
    ) -> Result<(), String> {
        let digest = *blake3::hash(capability.as_bytes()).as_bytes();
        self.node
            .audit_db()
            .append(
                actor_node_id,
                capability,
                status_code,
                digest,
                boottime_now_ms(),
            )
            .map(|_| ())
            .map_err(|e| {
                eprintln!("audit.db append failed for `{capability}`: {e}");
                format!("Audit logging failed: {e}")
            })
    }

    fn response_status_code(resp: &TargetResponse) -> u32 {
        match resp {
            TargetResponse::Result(r) => r.status as u32,
            TargetResponse::ConfirmationRequest(_) => 100,
            TargetResponse::Error(e) => 1_000 + e.code as u32,
        }
    }

    fn frame_status_code(frame: &pb::Frame) -> u32 {
        match &frame.body {
            Some(pb::frame::Body::Result(r)) => r.status as u32,
            Some(pb::frame::Body::ConfirmationRequest(_)) => 100,
            Some(pb::frame::Body::Error(e)) => 1_000 + e.code as u32,
            _ => 0,
        }
    }

    fn to_frame(resp: TargetResponse) -> pb::Frame {
        pb::Frame {
            freshness_token: None,
            body: Some(resp.into_frame_body()),
        }
    }

    fn error_frame(req_id: Vec<u8>, code: pb::ErrorCode, msg: impl Into<String>) -> pb::Frame {
        pb::Frame {
            freshness_token: None,
            body: Some(pb::frame::Body::Error(pb::Error {
                request_id: req_id,
                code: code as i32,
                message: msg.into(),
            })),
        }
    }

    fn map_transport_error(req_id: Vec<u8>, err: TransportError) -> pb::Frame {
        let code = match &err {
            TransportError::PeerUnknownOrRevoked(_) | TransportError::RoleDenied(_) => {
                pb::ErrorCode::Denied
            }
            _ => pb::ErrorCode::Unspecified,
        };
        Self::error_frame(req_id, code, err.to_string())
    }

    fn record_remote_challenge(&self, frame: &pb::Frame, peer_id: [u8; 32]) {
        if let Some(pb::frame::Body::ConfirmationRequest(req)) = &frame.body {
            self.pending_remote_challenges
                .lock()
                .expect("remote challenges mutex poisoned")
                .insert(req.challenge_id.clone(), peer_id);
        }
    }

    fn record_remote_request(&self, req_id: &[u8], peer_id: [u8; 32]) {
        if !req_id.is_empty() {
            self.recent_remote_requests
                .lock()
                .expect("remote requests mutex poisoned")
                .insert(req_id.to_vec(), peer_id);
        }
    }

    async fn open_peer_session(
        &self,
        peer_id: &[u8; 32],
    ) -> Result<libofo_node::ControllerSession, TransportError> {
        let (Some(warm), Some(neg)) = (&self.warm_cache, &self.negative_cache) else {
            return Err(TransportError::RoleDenied(
                "This node is running in target-only mode and cannot forward remote Controller commands."
                    .into(),
            ));
        };
        let (sess, _) = open_session_happy_eyeballs(
            &self.node,
            peer_id,
            warm,
            neg,
            HappyEyeballsConfig::default(),
            None,
            ControllerSessionConfig::default(),
            Arc::new(BoottimeClockSource),
        )
        .await?;
        Ok(sess)
    }

    async fn forward_command_to_peer(
        &self,
        peer_id: [u8; 32],
        req_id: Vec<u8>,
        cmd: pb::Command,
    ) -> Vec<pb::Frame> {
        self.record_remote_request(&req_id, peer_id);
        let cap_name = cmd.capability.clone();
        let frame = match self.open_peer_session(&peer_id).await {
            Ok(mut sess) => match sess.send_command(cmd).await {
                Ok(f) => {
                    self.record_remote_challenge(&f, peer_id);
                    f
                }
                Err(err) => Self::map_transport_error(req_id.clone(), err),
            },
            Err(err) => Self::map_transport_error(req_id.clone(), err),
        };
        let self_id = *self.node.identity().node_id();
        if let Err(err) = self.audit_outcome(self_id, &cap_name, Self::frame_status_code(&frame)) {
            return vec![Self::error_frame(req_id, pb::ErrorCode::Denied, err)];
        }
        vec![frame]
    }

    async fn forward_plan_to_peer(
        &self,
        peer_id: [u8; 32],
        req_id: Vec<u8>,
        plan: pb::Plan,
    ) -> Vec<pb::Frame> {
        self.record_remote_request(&req_id, peer_id);
        let frame = match self.open_peer_session(&peer_id).await {
            Ok(mut sess) => match sess.send_plan(plan).await {
                Ok(f) => {
                    self.record_remote_challenge(&f, peer_id);
                    f
                }
                Err(err) => Self::map_transport_error(req_id.clone(), err),
            },
            Err(err) => Self::map_transport_error(req_id.clone(), err),
        };
        let self_id = *self.node.identity().node_id();
        if let Err(err) = self.audit_outcome(self_id, "plan", Self::frame_status_code(&frame)) {
            return vec![Self::error_frame(req_id, pb::ErrorCode::Denied, err)];
        }
        vec![frame]
    }
}

impl LocalCommandHandler for OfodCommandHandler {
    fn capability_list(&self) -> BoxFuture<'_, Result<pb::CapabilityList, NodeError>> {
        let list = self.engine.as_ref().map(|e| e.build_manifest().0);
        Box::pin(async move {
            Ok(list.unwrap_or(pb::CapabilityList {
                capabilities: Vec::new(),
            }))
        })
    }

    fn issue_freshness_token(
        &self,
        ctx: CommandContext,
    ) -> BoxFuture<'_, Result<[u8; 16], NodeError>> {
        let actor_id = self.actor_node_id(&ctx);
        let session_id = ctx.session_id;
        let engine = self.engine.clone();
        let node = Arc::clone(&self.node);
        Box::pin(async move {
            if let Some(engine) = engine {
                engine
                    .issue_session_freshness_token(actor_id, session_id)
                    .map_err(|err| NodeError::InvalidArgument(err.message))
            } else {
                libofo_node::DefaultCommandHandler::new(node)
                    .issue_freshness_token(ctx)
                    .await
            }
        })
    }

    fn session_closed(&self, ctx: CommandContext) {
        if let Some(sid) = ctx.session_id
            && let Some(engine) = &self.engine
        {
            let actor_id = self.actor_node_id(&ctx);
            engine.discard_session_tokens(&actor_id, sid);
        }
    }

    fn handle_command(
        &self,
        ctx: CommandContext,
        cmd: pb::Command,
    ) -> BoxFuture<'_, Vec<pb::Frame>> {
        let actor_id = self.actor_node_id(&ctx);
        let session_id = ctx.session_id;
        let cap_name = cmd.capability.clone();
        let req_id = cmd.meta.as_ref().map(|m| m.id.clone()).unwrap_or_default();
        let self_id = *self.node.identity().node_id();
        let is_remote_source = ctx.authenticated_source_node.is_some();
        Box::pin(async move {
            let target_bytes = cmd
                .meta
                .as_ref()
                .map(|m| m.target_node.as_slice())
                .unwrap_or(&[]);

            if is_remote_source {
                if cmd.meta.is_none() || target_bytes != self_id {
                    return vec![Self::error_frame(
                        req_id,
                        pb::ErrorCode::Denied,
                        "Request target does not match this node.",
                    )];
                }
            } else if !target_bytes.is_empty() && target_bytes != self_id {
                if let Ok(peer_id) = <[u8; 32]>::try_from(target_bytes) {
                    return self.forward_command_to_peer(peer_id, req_id, cmd).await;
                }
                return vec![Self::error_frame(
                    req_id,
                    pb::ErrorCode::InvalidArgs,
                    "Request target_node must be empty or 32 bytes.",
                )];
            }

            let Some(engine) = &self.engine else {
                return vec![Self::error_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "This node is running in controller-only mode and cannot execute local Target actions.",
                )];
            };

            self.sync_policy_from_db();

            let resp = engine
                .handle_command_in_session(actor_id, session_id, cmd)
                .await;
            if cap_name == "control.kill"
                && matches!(
                    &resp,
                    TargetResponse::Result(r)
                        if r.status == pb::Status::Killed as i32
                            || r.status == pb::Status::KillPendingNonInterruptible as i32
                )
                && let Some(target_db) = self.node.target_db()
                && let Err(err) = target_db.set_killed(true, Some(boottime_now_ms()))
            {
                eprintln!("failed to persist kill state in target.db: {err}");
            }

            if let Err(err) =
                self.audit_outcome(actor_id, &cap_name, Self::response_status_code(&resp))
            {
                return vec![Self::error_frame(req_id, pb::ErrorCode::Denied, err)];
            }
            vec![Self::to_frame(resp)]
        })
    }

    fn handle_plan(&self, ctx: CommandContext, plan: pb::Plan) -> BoxFuture<'_, Vec<pb::Frame>> {
        let actor_id = self.actor_node_id(&ctx);
        let session_id = ctx.session_id;
        let req_id = plan.meta.as_ref().map(|m| m.id.clone()).unwrap_or_default();
        let self_id = *self.node.identity().node_id();
        let is_remote_source = ctx.authenticated_source_node.is_some();
        Box::pin(async move {
            let target_bytes = plan
                .meta
                .as_ref()
                .map(|m| m.target_node.as_slice())
                .unwrap_or(&[]);

            if is_remote_source {
                if plan.meta.is_none() || target_bytes != self_id {
                    return vec![Self::error_frame(
                        req_id,
                        pb::ErrorCode::Denied,
                        "Request target does not match this node.",
                    )];
                }
            } else if !target_bytes.is_empty() && target_bytes != self_id {
                if let Ok(peer_id) = <[u8; 32]>::try_from(target_bytes) {
                    return self.forward_plan_to_peer(peer_id, req_id, plan).await;
                }
                return vec![Self::error_frame(
                    req_id,
                    pb::ErrorCode::InvalidArgs,
                    "Request target_node must be empty or 32 bytes.",
                )];
            }

            let Some(engine) = &self.engine else {
                return vec![Self::error_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "This node is running in controller-only mode and cannot execute local Target actions.",
                )];
            };

            self.sync_policy_from_db();
            let resp = engine
                .handle_plan_in_session(actor_id, session_id, plan)
                .await;
            if let Err(err) =
                self.audit_outcome(actor_id, "plan", Self::response_status_code(&resp))
            {
                return vec![Self::error_frame(req_id, pb::ErrorCode::Denied, err)];
            }
            vec![Self::to_frame(resp)]
        })
    }

    fn handle_cancel(
        &self,
        ctx: CommandContext,
        cancel: pb::Cancel,
    ) -> BoxFuture<'_, Vec<pb::Frame>> {
        let actor_id = self.actor_node_id(&ctx);
        let is_remote_source = ctx.authenticated_source_node.is_some();
        Box::pin(async move {
            if !is_remote_source && let Some(pb::cancel::What::RequestId(req_id)) = &cancel.what {
                let remote_peer = self
                    .recent_remote_requests
                    .lock()
                    .expect("remote requests mutex poisoned")
                    .get(req_id);
                if let Some(peer_id) = remote_peer {
                    let frame = match self.open_peer_session(&peer_id).await {
                        Ok(mut sess) => match sess.send_cancel(cancel).await {
                            Ok(f) => f,
                            Err(err) => Self::map_transport_error(Vec::new(), err),
                        },
                        Err(err) => Self::map_transport_error(Vec::new(), err),
                    };
                    let self_id = *self.node.identity().node_id();
                    if let Err(err) = self.audit_outcome(
                        self_id,
                        "control.cancel",
                        Self::frame_status_code(&frame),
                    ) {
                        return vec![Self::error_frame(Vec::new(), pb::ErrorCode::Denied, err)];
                    }
                    return vec![frame];
                }
            }

            let Some(engine) = &self.engine else {
                return vec![Self::error_frame(
                    Vec::new(),
                    pb::ErrorCode::Denied,
                    "This node is running in controller-only mode and cannot cancel local Target actions.",
                )];
            };
            let cancelled = engine.handle_cancel(actor_id, cancel);
            if let Err(err) =
                self.audit_outcome(actor_id, "control.cancel", pb::Status::Cancelled as u32)
            {
                return vec![Self::error_frame(Vec::new(), pb::ErrorCode::Denied, err)];
            }
            vec![pb::Frame {
                freshness_token: None,
                body: Some(pb::frame::Body::Result(pb::Result {
                    request_id: Vec::new(),
                    status: pb::Status::Cancelled as i32,
                    values: vec![pb::Arg {
                        name: "cancelled".into(),
                        value: Some(pb::arg::Value::IntValue(cancelled as i64)),
                    }],
                    files: Vec::new(),
                    items: Vec::new(),
                    pending_request_ids: Vec::new(),
                })),
            }]
        })
    }

    fn handle_confirmation_reply(
        &self,
        ctx: CommandContext,
        reply: pb::ConfirmationReply,
    ) -> BoxFuture<'_, Vec<pb::Frame>> {
        let actor_id = self.actor_node_id(&ctx);
        let req_id = reply.challenge_id.clone();
        let is_remote_source = ctx.authenticated_source_node.is_some();
        Box::pin(async move {
            if !is_remote_source {
                let remote_peer = self
                    .pending_remote_challenges
                    .lock()
                    .expect("remote challenges mutex poisoned")
                    .remove(&reply.challenge_id);
                if let Some(peer_id) = remote_peer {
                    let frame = match self.open_peer_session(&peer_id).await {
                        Ok(mut sess) => match sess.send_confirmation_reply(reply).await {
                            Ok(f) => f,
                            Err(err) => Self::map_transport_error(req_id.clone(), err),
                        },
                        Err(err) => Self::map_transport_error(req_id.clone(), err),
                    };
                    let self_id = *self.node.identity().node_id();
                    if let Err(err) = self.audit_outcome(
                        self_id,
                        "confirmation.reply",
                        Self::frame_status_code(&frame),
                    ) {
                        return vec![Self::error_frame(req_id, pb::ErrorCode::Denied, err)];
                    }
                    return vec![frame];
                }
            }

            let Some(engine) = &self.engine else {
                return vec![Self::error_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "This node is running in controller-only mode and cannot execute local Target actions.",
                )];
            };

            self.sync_policy_from_db();
            let resp = engine.handle_confirmation_reply(actor_id, reply).await;
            if let Err(err) = self.audit_outcome(
                actor_id,
                "confirmation.reply",
                Self::response_status_code(&resp),
            ) {
                return vec![Self::error_frame(req_id, pb::ErrorCode::Denied, err)];
            }
            vec![Self::to_frame(resp)]
        })
    }

    fn handle_event(
        &self,
        _ctx: CommandContext,
        _event: pb::Event,
    ) -> BoxFuture<'_, Vec<pb::Frame>> {
        Box::pin(async move { Vec::new() })
    }
}

fn default_self_grant() -> ControllerGrant {
    ControllerGrant {
        max_tier: Tier::Disruptive,
        allowed_capabilities: CapabilityId::ALL.iter().copied().collect(),
        allow_kill: true,
    }
}

fn default_data_dir() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
        return PathBuf::from(xdg).join("ofo");
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join(".local/share/ofo");
    }
    PathBuf::from(".ofo")
}

fn build_local_target_engine(node: &OfoNode) -> Arc<TargetEngine> {
    let node_id = *node.identity().node_id();
    let allowlists = Arc::new(AllowlistConfig::default());
    let polkit = Arc::new(DefaultPolkitChecker::default());
    let adapters = AdapterRegistry::new(ProcessExecutor::new(), allowlists, polkit);

    let mut policy = TargetPolicy::new();
    policy.set_grant(node_id, default_self_grant());
    if let Some(target_db) = node.target_db()
        && let Ok(state) = target_db.node_state()
    {
        policy.set_remote_control_killed(state.killed);
    }

    Arc::new(TargetEngine::new(node_id, adapters).with_policy(policy))
}

#[derive(Default)]
struct OfodDiscoveryObserver {
    listening_port: std::sync::Mutex<Option<u16>>,
    advertiser: std::sync::Mutex<Option<Arc<MdnsAdvertiser>>>,
}

impl OfodDiscoveryObserver {
    fn set_listening_port(&self, port: u16) {
        *self.listening_port.lock().expect("port mutex poisoned") = Some(port);
    }

    fn set_advertiser(&self, adv: Arc<MdnsAdvertiser>) {
        *self.advertiser.lock().expect("advertiser mutex poisoned") = Some(adv);
    }

    fn clear_advertiser(&self) {
        *self.advertiser.lock().expect("advertiser mutex poisoned") = None;
    }
}

impl DiscoveryObserver for OfodDiscoveryObserver {
    fn on_visibility_changed(&self, visibility: Visibility) -> Result<(), NodeError> {
        let adv = self
            .advertiser
            .lock()
            .expect("advertiser mutex poisoned")
            .clone();
        if let Some(adv) = adv {
            adv.set_visibility(visibility)
                .map_err(|e| NodeError::Ipc(format!("mDNS visibility update failed: {e}")))?;
        }
        Ok(())
    }

    fn discovery_status(&self) -> DiscoveryStatus {
        let listening_port = *self.listening_port.lock().expect("port mutex poisoned");
        let advertised_hostname = self
            .advertiser
            .lock()
            .expect("advertiser mutex poisoned")
            .as_ref()
            .and_then(|adv| adv.advertised_hostname());
        DiscoveryStatus {
            listening_port,
            advertised_hostname,
        }
    }
}

async fn wait_for_shutdown() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate()).expect("failed to register SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

async fn run(args: Args) -> Result<(), Box<dyn std::error::Error>> {
    let data_dir = args.data_dir.unwrap_or_else(default_data_dir);
    let mode: NodeMode = args.mode.into();

    let node = Arc::new(OfoNode::open(&data_dir, mode)?);
    let display_id = node.identity().display_id().to_owned();

    let local_auth: Arc<dyn libofo_node::FreshLocalAuth> = if args.dev_same_uid_auth {
        Arc::new(SameUidLocalAuth)
    } else {
        Arc::new(PolkitLocalAuth)
    };

    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    let (warm_cache, negative_cache, _mdns_browser) = if mode.has_controller() {
        let warm = Arc::new(WarmDiscoveryCache::new());
        let neg = Arc::new(NegativeEndpointCache::default());
        let browser = match MdnsBrowser::start(&node, Arc::clone(&warm), shutdown_rx.clone()) {
            Ok(b) => Some(b),
            Err(err) => {
                eprintln!(
                    "ofod warning: mDNS browser unavailable ({err}); remote routing will use cached endpoints."
                );
                None
            }
        };
        (Some(warm), Some(neg), browser)
    } else {
        (None, None, None)
    };

    let discovery_observer = Arc::new(OfodDiscoveryObserver::default());
    let engine = if mode.has_target() {
        Some(build_local_target_engine(&node))
    } else {
        None
    };
    let handler = Arc::new(OfodCommandHandler::new(
        Arc::clone(&node),
        engine,
        warm_cache,
        negative_cache,
    ));
    handler.sync_policy_from_db();

    let (runtime, pairing_coord): (Arc<dyn NodeRuntime>, Option<Arc<PairingCoordinator>>) =
        if mode.has_target() {
            let coord = Arc::new(PairingCoordinator::new(Arc::clone(&node)));
            let rt = Arc::new(
                OfoNodeRuntime::builder(node)
                    .with_command_handler(handler)
                    .with_pairing_handler(Arc::clone(&coord) as _)
                    .with_local_auth(local_auth)
                    .with_discovery_observer(Arc::clone(&discovery_observer) as _)
                    .build(),
            );
            (rt, Some(coord))
        } else {
            let rt = Arc::new(
                OfoNodeRuntime::builder(node)
                    .with_command_handler(handler)
                    .with_local_auth(local_auth)
                    .build(),
            );
            (rt, None)
        };

    let control_path = data_dir.join(CONTROL_SOCK_NAME);
    let admin_path = data_dir.join(ADMIN_SOCK_NAME);

    let control_server = ControlServer::bind(&control_path, Arc::clone(&runtime))?;
    let admin_server = AdminServer::bind(&admin_path, Arc::clone(&runtime))?;

    let pairing_coord_for_mdns = pairing_coord.clone();
    let tcp_listener = if runtime.node().can_bind_target_listener() {
        let mut listener =
            TargetTcpListener::bind(Arc::clone(&runtime), args.bind_ip, args.port).await?;
        if let Some(coord) = pairing_coord {
            listener = listener.with_pairing_coordinator(coord);
        }
        let info = *listener.bound_info();
        if info.used_fallback {
            eprintln!(
                "ofod port {} was in use; fell back to {} and saved transport.json",
                info.requested_port,
                info.local_addr.port()
            );
        }
        discovery_observer.set_listening_port(info.local_addr.port());
        Some(listener)
    } else {
        None
    };

    let mdns_pairing_task = if let Some(listener) = &tcp_listener {
        let listening_port = listener.local_addr().port();
        let initial_visibility = runtime
            .node()
            .target_db()
            .and_then(|db| db.node_state().ok())
            .map(|s| s.visibility)
            .unwrap_or(Visibility::Discoverable);
        match MdnsAdvertiser::new(runtime.node(), listening_port, initial_visibility) {
            Ok(adv) => {
                let adv = Arc::new(adv);
                discovery_observer.set_advertiser(Arc::clone(&adv));
                if let Some(coord) = pairing_coord_for_mdns {
                    let mut pairing_rx = coord.subscribe_pairing_open();
                    let _ = adv.set_pairing_open(*pairing_rx.borrow_and_update());
                    let mut pairing_shutdown = shutdown_rx.clone();
                    let adv_sync = Arc::clone(&adv);
                    Some(tokio::spawn(async move {
                        loop {
                            tokio::select! {
                                changed = pairing_shutdown.changed() => {
                                    if changed.is_err() || *pairing_shutdown.borrow() {
                                        break;
                                    }
                                }
                                changed = pairing_rx.changed() => {
                                    if changed.is_err() {
                                        break;
                                    }
                                    let open = *pairing_rx.borrow_and_update();
                                    if let Err(err) = adv_sync.set_pairing_open(open) {
                                        eprintln!("ofod warning: failed to update mDNS pairing TXT flag: {err}");
                                    }
                                }
                            }
                        }
                    }))
                } else {
                    None
                }
            }
            Err(err) => {
                eprintln!(
                    "ofod warning: mDNS discovery unavailable ({err}); LAN connections will use cached endpoints."
                );
                None
            }
        }
    } else {
        None
    };

    let control_task = tokio::spawn(control_server.serve(shutdown_rx.clone()));
    let admin_task = tokio::spawn(admin_server.serve(shutdown_rx.clone()));
    let tcp_addr = tcp_listener.as_ref().map(|l| l.local_addr());
    let tcp_task = tcp_listener.map(|l| tokio::spawn(l.serve(shutdown_rx)));

    match tcp_addr {
        Some(addr) => eprintln!(
            "ofod ready (node {display_id}, mode {:?}, lan: {addr}, control: {}, admin: {})",
            mode,
            control_path.display(),
            admin_path.display()
        ),
        None => eprintln!(
            "ofod ready (node {display_id}, mode {:?}, lan: disabled, control: {}, admin: {})",
            mode,
            control_path.display(),
            admin_path.display()
        ),
    }

    wait_for_shutdown().await;
    let _ = shutdown_tx.send(true);

    if let Some(task) = mdns_pairing_task {
        let _ = task.await;
    }
    discovery_observer.clear_advertiser();
    let _ = control_task.await;
    let _ = admin_task.await;
    if let Some(task) = tcp_task {
        let _ = task.await;
    }
    eprintln!("ofod stopped.");
    Ok(())
}

#[tokio::main]
async fn main() -> ExitCode {
    let args = Args::parse();
    if let Err(err) = run(args).await {
        eprintln!("ofod failed: {err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use libofo_node::{DiscoveredEndpoint, PairedControllerRecord, PeerRecord};
    use ofo_proto::PROTOCOL_VERSION;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(tag: &str) -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(1);
            let n = SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("ofo-ofod-test-{tag}-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn cmd_for_target(target_node: Vec<u8>, capability: &str, dry_run: bool) -> pb::Command {
        pb::Command {
            meta: Some(pb::RequestMeta {
                id: vec![9; 16],
                protocol_version: u32::from(PROTOCOL_VERSION),
                target_node,
                freshness_token: Vec::new(),
                user_id: String::new(),
                auth_method: pb::AuthMethod::DeviceUnlock as i32,
                origin: pb::Origin::Text as i32,
                issued_at_unix_ms: 1_798_156_800_000,
                dry_run,
            }),
            batch_id: None,
            capability: capability.into(),
            args: Vec::new(),
        }
    }

    #[tokio::test]
    async fn controller_only_denies_local_blocks_relay_and_routes_remote_peer_with_audit() {
        let ctrl_dir = TestDir::new("ctrl");
        let tgt_dir = TestDir::new("tgt");

        let ctrl_node = Arc::new(OfoNode::open(&ctrl_dir.0, NodeMode::Controller).unwrap());
        let tgt_node = Arc::new(OfoNode::open(&tgt_dir.0, NodeMode::Target).unwrap());

        let ctrl_id = *ctrl_node.identity().node_id();
        let tgt_id = *tgt_node.identity().node_id();

        ctrl_node
            .controller_db()
            .unwrap()
            .upsert_peer(&PeerRecord {
                node_id: tgt_id,
                display_id: tgt_node.identity().display_id().to_owned(),
                name: "remote-target".into(),
                static_pubkey: *tgt_node.identity().public_key(),
                paired_at_unix_ms: 1_798_156_800_000,
                revoked: false,
            })
            .unwrap();
        let tdb = tgt_node.target_db().unwrap();
        tdb.upsert_paired_controller(&PairedControllerRecord {
            controller_node_id: ctrl_id,
            display_id: ctrl_node.identity().display_id().to_owned(),
            name: "local-ctrl".into(),
            static_pubkey: *ctrl_node.identity().public_key(),
            paired_at_unix_ms: 1_798_156_800_000,
            revoked: false,
        })
        .unwrap();
        tdb.set_controller_grant(
            &ctrl_id,
            "device.battery",
            GrantPolicy::Run,
            1_798_156_800_000,
        )
        .unwrap();

        let tgt_engine = build_local_target_engine(&tgt_node);
        let tgt_handler = Arc::new(OfodCommandHandler::new(
            Arc::clone(&tgt_node),
            Some(tgt_engine),
            None,
            None,
        ));
        tgt_handler.sync_policy_from_db();
        let tgt_rt = Arc::new(
            OfoNodeRuntime::builder(Arc::clone(&tgt_node))
                .with_command_handler(tgt_handler)
                .build(),
        );
        let listener = TargetTcpListener::bind(tgt_rt, IpAddr::V4(Ipv4Addr::LOCALHOST), Some(0))
            .await
            .unwrap();
        let tgt_addr = listener.local_addr();
        let (shut_tx, shut_rx) = watch::channel(false);
        let srv = tokio::spawn(listener.serve(shut_rx));

        let warm_cache = Arc::new(WarmDiscoveryCache::new());
        warm_cache.upsert_candidate(DiscoveredEndpoint {
            addr: tgt_addr,
            ephemeral_label: "ofo-test01".into(),
            pairing_open: false,
        });
        let neg_cache = Arc::new(NegativeEndpointCache::default());

        let ctrl_handler = OfodCommandHandler::new(
            Arc::clone(&ctrl_node),
            None,
            Some(warm_cache),
            Some(neg_cache),
        );

        let local_ctx = CommandContext {
            peer_uid: Some(1000),
            peer_pid: Some(1),
            mode: NodeMode::Controller,
            authenticated_source_node: None,
            session_id: None,
        };

        // 1. Controller-only denies local Target commands.
        let local_denied = ctrl_handler
            .handle_command(
                local_ctx.clone(),
                cmd_for_target(Vec::new(), "device.battery", true),
            )
            .await;
        assert!(matches!(
            local_denied.first().and_then(|f| f.body.as_ref()),
            Some(pb::frame::Body::Error(e)) if e.code == pb::ErrorCode::Denied as i32
        ));

        // 2. Remote authenticated source with non-matching target_node is never relayed.
        let remote_ctx = CommandContext {
            peer_uid: None,
            peer_pid: None,
            mode: NodeMode::Dual,
            authenticated_source_node: Some([7u8; 32]),
            session_id: Some(1),
        };
        let relay_denied = ctrl_handler
            .handle_command(
                remote_ctx,
                cmd_for_target(tgt_id.to_vec(), "device.battery", true),
            )
            .await;
        assert!(matches!(
            relay_denied.first().and_then(|f| f.body.as_ref()),
            Some(pb::frame::Body::Error(e)) if e.code == pb::ErrorCode::Denied as i32
        ));

        // 3. Local control.sock routes remote Peer command over Noise_IK & writes Controller audit.db.
        let remote_ok = ctrl_handler
            .handle_command(
                local_ctx,
                cmd_for_target(tgt_id.to_vec(), "device.battery", true),
            )
            .await;
        assert!(matches!(
            remote_ok.first().and_then(|f| f.body.as_ref()),
            Some(pb::frame::Body::Result(r)) if r.status == pb::Status::Ok as i32
        ));
        let audit_report = ctrl_node.audit_db().verify_integrity().unwrap();
        assert_eq!(audit_report.entry_count, 1);

        let _ = shut_tx.send(true);
        srv.await.unwrap().unwrap();
    }
}
