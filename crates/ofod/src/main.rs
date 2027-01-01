//! `ofod`: desktop daemon wrapping `libofo_node` and `ofo-target::TargetEngine`
//! over split `0600` local IPC sockets.

#[cfg(feature = "target")]
use std::collections::HashSet;
use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
#[cfg(feature = "voice-sherpa")]
use std::path::Path;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};

use clap::{Parser, ValueEnum};
#[cfg(feature = "target")]
use libofo_node::GrantPolicy;
use libofo_node::{
    AdminServer, BoottimeClockSource, BoxFuture, CommandContext, ControlServer,
    ControllerSessionConfig, DiscoveryObserver, DiscoveryStatus, FreshLocalAuth,
    HappyEyeballsConfig, LocalCommandHandler, MdnsAdvertiser, MdnsBrowser, NegativeEndpointCache,
    NodeError, NodeMode, NodeRuntime, OfoNode, OfoNodeRuntime, OtpEnrollmentInfo,
    PairingCoordinator, PairingHandler, PolkitLocalAuth, SameUidLocalAuth, TargetTcpListener,
    TransportError, Visibility, WarmDiscoveryCache, boottime_now_ms, open_session_happy_eyeballs,
    resolve_ipc_socket_paths,
};
#[cfg(any(feature = "controller", feature = "target"))]
use ofo_catalog::CapabilityId;
#[cfg(feature = "target")]
use ofo_catalog::Tier;
use ofo_proto::pb;
#[cfg(feature = "target")]
use ofo_target::{
    AdapterRegistry, AllowlistConfig, ControllerGrant, DefaultPolkitChecker, NodeId, OtpError,
    OtpVerifier, ProcessExecutor, SecretStore, TargetEngine, TargetPolicy, TargetResponse,
    current_unix_secs, verify_totp_code,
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
    #[arg(long, default_value_t = IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED))]
    bind_ip: IpAddr,

    /// Optional TCP port override for Target LAN listener (`target` / `dual` modes only; defaults to 15615 with fallback).
    #[arg(long)]
    port: Option<u16>,

    /// Directory containing BLAKE3-verified offline voice models (`controller` / `dual` with `voice-sherpa`).
    #[arg(long)]
    models_root: Option<PathBuf>,
}

#[cfg(feature = "bluer")]
mod ble;
#[cfg(feature = "cpal-ring")]
mod ring;

#[cfg(feature = "voice-sherpa")]
mod voice;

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
    #[cfg(feature = "target")]
    engine: Option<Arc<TargetEngine>>,
    warm_cache: Option<Arc<WarmDiscoveryCache>>,
    negative_cache: Option<Arc<NegativeEndpointCache>>,
    pending_remote_challenges: Mutex<BoundedPeerMap>,
    recent_remote_requests: Mutex<BoundedPeerMap>,
    #[cfg(feature = "controller")]
    intent_pipeline: ofo_controller::IntentPipeline,
    #[cfg(feature = "controller")]
    sessions: Mutex<ofo_controller::SessionManager>,
}

impl OfodCommandHandler {
    fn new(
        node: Arc<OfoNode>,
        #[cfg(feature = "target")] engine: Option<Arc<TargetEngine>>,
        warm_cache: Option<Arc<WarmDiscoveryCache>>,
        negative_cache: Option<Arc<NegativeEndpointCache>>,
    ) -> Self {
        Self {
            node,
            #[cfg(feature = "target")]
            engine,
            warm_cache,
            negative_cache,
            pending_remote_challenges: Mutex::new(BoundedPeerMap::default()),
            recent_remote_requests: Mutex::new(BoundedPeerMap::default()),
            #[cfg(feature = "controller")]
            intent_pipeline: ofo_controller::IntentPipeline::default(),
            #[cfg(feature = "controller")]
            sessions: Mutex::new(ofo_controller::SessionManager::default()),
        }
    }

    #[cfg(feature = "controller")]
    fn build_live_directory(&self) -> ofo_controller::PeerDirectory {
        let self_id = *self.node.identity().node_id();
        let mut dir = ofo_controller::PeerDirectory::new(
            self_id,
            self.node.identity().display_id(),
            !self.node.mode().has_target(),
        );
        if let Some(cdb) = self.node.controller_db()
            && let Ok(peers) = cdb.list_peers(false)
        {
            for p in peers {
                let display_name = libofo_node::peer_label_or_short(&p.name, &p.display_id);
                dir.upsert_peer(ofo_controller::PeerInfo::new(p.node_id, display_name));
            }
        }
        dir
    }

    #[cfg(feature = "controller")]
    fn resolve_text_submit(
        &self,
        req_id: Vec<u8>,
        cmd: pb::Command,
    ) -> Result<pb::Command, Vec<pb::Frame>> {
        let text = cmd
            .args
            .iter()
            .find(|a| a.name == "text")
            .and_then(|a| match &a.value {
                Some(pb::arg::Value::StringValue(s)) => Some(s.as_str()),
                _ => None,
            })
            .unwrap_or("")
            .trim();
        if text.is_empty() {
            return Err(vec![Self::error_frame(
                req_id,
                pb::ErrorCode::InvalidArgs,
                "Missing `text` argument.",
            )]);
        }
        let surface_id = cmd
            .args
            .iter()
            .find(|a| a.name == "surface_id")
            .and_then(|a| match &a.value {
                Some(pb::arg::Value::StringValue(s)) => Some(s.as_str()),
                _ => None,
            })
            .unwrap_or("default");

        let surface = ofo_controller::UiSurfaceId::custom(surface_id);
        let dir = self.build_live_directory();
        let input = ofo_controller::PipelineInput::from_text(text);
        let output = {
            let mut sessions = self.sessions.lock().expect("sessions mutex poisoned");
            self.intent_pipeline
                .evaluate(&surface, &mut sessions, &dir, &input)
        };

        let self_id = *self.node.identity().node_id();
        match output.outcome {
            ofo_controller::PipelineOutcome::Ready(resolved) => {
                let mut target_node = match &resolved.target {
                    ofo_controller::TargetRef::Node(n) => n.node_id.to_vec(),
                    ofo_controller::TargetRef::Group { .. } => resolved
                        .target
                        .nodes()
                        .first()
                        .map(|n| n.node_id.to_vec())
                        .unwrap_or_default(),
                };
                if target_node == self_id
                    && resolved.capability != CapabilityId::ControlKill
                    && !libofo_node::mentions_local_target(text)
                {
                    target_node.clear();
                }
                let mut meta = cmd.meta.unwrap_or_default();
                meta.target_node = target_node;
                meta.origin = pb::Origin::Text as i32;
                Ok(pb::Command {
                    meta: Some(meta),
                    capability: resolved.capability.as_str().to_owned(),
                    args: resolved.to_proto_args(),
                    batch_id: None,
                })
            }
            ofo_controller::PipelineOutcome::NeedsConfirmation {
                challenge_id,
                prompt,
                ..
            } => Err(vec![pb::Frame {
                freshness_token: None,
                body: Some(pb::frame::Body::Result(pb::Result {
                    request_id: req_id,
                    status: pb::Status::Ok as i32,
                    values: vec![
                        pb::Arg {
                            name: "status".into(),
                            value: Some(pb::arg::Value::StringValue(
                                "confirmation_required".into(),
                            )),
                        },
                        pb::Arg {
                            name: "challenge_id".into(),
                            value: Some(pb::arg::Value::StringValue(
                                challenge_id
                                    .iter()
                                    .map(|b| format!("{b:02x}"))
                                    .collect::<String>(),
                            )),
                        },
                        pb::Arg {
                            name: "message".into(),
                            value: Some(pb::arg::Value::StringValue(prompt)),
                        },
                    ],
                    files: Vec::new(),
                    items: Vec::new(),
                    pending_request_ids: Vec::new(),
                })),
            }]),
            ofo_controller::PipelineOutcome::NeedsClarification { prompt, .. } => {
                Err(vec![Self::error_frame(
                    req_id,
                    pb::ErrorCode::InvalidArgs,
                    prompt,
                )])
            }
            ofo_controller::PipelineOutcome::Cancel { .. } => Err(vec![pb::Frame {
                freshness_token: None,
                body: Some(pb::frame::Body::Result(pb::Result {
                    request_id: req_id,
                    status: pb::Status::Cancelled as i32,
                    values: vec![pb::Arg {
                        name: "message".into(),
                        value: Some(pb::arg::Value::StringValue("Cancelled.".into())),
                    }],
                    files: Vec::new(),
                    items: Vec::new(),
                    pending_request_ids: Vec::new(),
                })),
            }]),
            ofo_controller::PipelineOutcome::Refused { message, .. } => {
                Err(vec![Self::error_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    message,
                )])
            }
            ofo_controller::PipelineOutcome::Unmatched { message } => Err(vec![Self::error_frame(
                req_id,
                pb::ErrorCode::UnknownCapability,
                message,
            )]),
            ofo_controller::PipelineOutcome::ConfirmationDecision {
                approved,
                capability,
                args,
                target,
                ..
            } => {
                if !approved {
                    return Err(vec![pb::Frame {
                        freshness_token: None,
                        body: Some(pb::frame::Body::Result(pb::Result {
                            request_id: req_id,
                            status: pb::Status::Cancelled as i32,
                            values: vec![pb::Arg {
                                name: "message".into(),
                                value: Some(pb::arg::Value::StringValue("Cancelled.".into())),
                            }],
                            files: Vec::new(),
                            items: Vec::new(),
                            pending_request_ids: Vec::new(),
                        })),
                    }]);
                }
                let def = capability.def();
                let resolved = ofo_controller::ResolvedCommand {
                    capability,
                    args,
                    target,
                    tier: def.tier,
                    approval_kind: def.tier.approval_kind(),
                    requires_fresh_controller_unlock: def.tier.requires_fresh_controller_unlock(),
                    bypasses_freshness_token: def.tier.bypasses_freshness_token(),
                };
                let target_node = match &resolved.target {
                    ofo_controller::TargetRef::Node(n) => n.node_id.to_vec(),
                    ofo_controller::TargetRef::Group { .. } => resolved
                        .target
                        .nodes()
                        .first()
                        .map(|n| n.node_id.to_vec())
                        .unwrap_or_default(),
                };
                let mut meta = cmd.meta.unwrap_or_default();
                meta.target_node = target_node;
                meta.origin = pb::Origin::Text as i32;
                Ok(pb::Command {
                    meta: Some(meta),
                    capability: resolved.capability.as_str().to_owned(),
                    args: resolved.to_proto_args(),
                    batch_id: None,
                })
            }
            ofo_controller::PipelineOutcome::TargetError(_) => Err(vec![Self::error_frame(
                req_id,
                pb::ErrorCode::InvalidArgs,
                output.message,
            )]),
        }
    }

    fn actor_node_id(&self, ctx: &CommandContext) -> [u8; 32] {
        ctx.authenticated_source_node
            .unwrap_or(*self.node.identity().node_id())
    }

    /// Synchronizes `target.db` kill-latch and active (non-revoked) per-Controller grants into `TargetEngine::policy()`.
    #[cfg(feature = "target")]
    fn sync_policy_from_db(&self) {
        let Some(engine) = &self.engine else {
            return;
        };
        let Some(target_db) = self.node.target_db() else {
            return;
        };

        let mut fresh_policy = TargetPolicy::new();
        match target_db.node_state() {
            Ok(state) => fresh_policy.set_remote_control_killed(state.killed),
            Err(_) => fresh_policy.set_remote_control_killed(true),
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

    #[cfg(feature = "target")]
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

    #[cfg(feature = "target")]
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
            libofo_node::cached_peer_manifest_hash(&self.node, peer_id),
            ControllerSessionConfig::from_settings(&self.node.settings()),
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
                    libofo_node::clear_peer_capabilities_if_unknown(&self.node, &peer_id, &f);
                    self.record_remote_challenge(&f, peer_id);
                    f
                }
                Err(err) => Self::map_transport_error(req_id.clone(), err),
            },
            Err(err) => Self::map_transport_error(req_id.clone(), err),
        };
        let self_id = *self.node.identity().node_id();
        let target_label = self
            .node
            .controller_db()
            .and_then(|db| db.get_peer(&peer_id).ok().flatten())
            .map(|p| libofo_node::peer_label_or_short(&p.name, &p.display_id));
        let mut frame = frame;
        if let (Some(label), Some(pb::frame::Body::Result(res))) = (target_label, &mut frame.body)
            && !res.values.iter().any(|a| a.name == "target_label")
        {
            res.values.push(pb::Arg {
                name: "target_label".to_owned(),
                value: Some(pb::arg::Value::StringValue(label)),
            });
        }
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
        #[cfg(feature = "target")]
        let list = self
            .engine
            .as_ref()
            .map(|e| e.build_manifest().0)
            .unwrap_or(pb::CapabilityList {
                capabilities: Vec::new(),
            });
        #[cfg(not(feature = "target"))]
        let list = pb::CapabilityList {
            capabilities: Vec::new(),
        };
        Box::pin(async move { Ok(list) })
    }

    fn issue_freshness_token(
        &self,
        ctx: CommandContext,
    ) -> BoxFuture<'_, Result<[u8; 16], NodeError>> {
        #[cfg(feature = "target")]
        {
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
        #[cfg(not(feature = "target"))]
        {
            let node = Arc::clone(&self.node);
            Box::pin(async move {
                libofo_node::DefaultCommandHandler::new(node)
                    .issue_freshness_token(ctx)
                    .await
            })
        }
    }

    fn session_closed(&self, ctx: CommandContext) {
        #[cfg(feature = "target")]
        if let Some(sid) = ctx.session_id
            && let Some(engine) = &self.engine
        {
            let actor_id = self.actor_node_id(&ctx);
            engine.discard_session_tokens(&actor_id, sid);
        }
        #[cfg(not(feature = "target"))]
        let _ = ctx;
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
            let (cmd, cap_name) = if !is_remote_source && cap_name == "command.text" {
                if !self.node.mode().has_controller() {
                    return vec![Self::error_frame(
                        req_id,
                        pb::ErrorCode::Denied,
                        "This node is running in target-only mode and cannot accept text commands.",
                    )];
                }
                #[cfg(feature = "controller")]
                match self.resolve_text_submit(req_id.clone(), cmd) {
                    Ok(resolved_cmd) => {
                        let resolved_cap = resolved_cmd.capability.clone();
                        (resolved_cmd, resolved_cap)
                    }
                    Err(frames) => return frames,
                }
                #[cfg(not(feature = "controller"))]
                {
                    let _ = cmd;
                    return vec![Self::error_frame(
                        req_id,
                        pb::ErrorCode::UnknownCapability,
                        "Text intent parsing is not enabled in this daemon build (requires `controller` feature).",
                    )];
                }
            } else {
                (cmd, cap_name)
            };

            if cap_name != "control.kill" && self.node.audit_db().is_restricted() {
                return vec![Self::error_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "Audit ledger is degraded; only control.kill is allowed until repaired.",
                )];
            }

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
            } else if !is_remote_source
                && target_bytes.is_empty()
                && cap_name != "control.kill"
                && let Some(active_id) = self
                    .node
                    .controller_db()
                    .and_then(|db| db.active_target().ok())
                    .flatten()
                && active_id != self_id
            {
                let mut forwarded = cmd;
                let meta = forwarded.meta.get_or_insert_with(pb::RequestMeta::default);
                meta.target_node = active_id.to_vec();
                return self
                    .forward_command_to_peer(active_id, req_id, forwarded)
                    .await;
            }

            #[cfg(not(feature = "target"))]
            {
                let _ = (actor_id, session_id, cmd);
                vec![Self::error_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "This `ofod` binary was built without the `target` feature and cannot execute local Target actions.",
                )]
            }
            #[cfg(feature = "target")]
            {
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
            }
        })
    }

    fn handle_plan(&self, ctx: CommandContext, plan: pb::Plan) -> BoxFuture<'_, Vec<pb::Frame>> {
        let actor_id = self.actor_node_id(&ctx);
        let session_id = ctx.session_id;
        let req_id = plan.meta.as_ref().map(|m| m.id.clone()).unwrap_or_default();
        let self_id = *self.node.identity().node_id();
        let is_remote_source = ctx.authenticated_source_node.is_some();
        Box::pin(async move {
            if self.node.audit_db().is_restricted() {
                return vec![Self::error_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "Audit ledger is degraded; plans are refused until repaired.",
                )];
            }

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
            } else if !is_remote_source
                && (target_bytes.is_empty() || target_bytes == self_id)
                && let Some(active_id) = self
                    .node
                    .controller_db()
                    .and_then(|db| db.active_target().ok())
                    .flatten()
                && active_id != self_id
            {
                let mut forwarded = plan;
                let meta = forwarded.meta.get_or_insert_with(pb::RequestMeta::default);
                meta.target_node = active_id.to_vec();
                return self
                    .forward_plan_to_peer(active_id, req_id, forwarded)
                    .await;
            }

            #[cfg(not(feature = "target"))]
            {
                let _ = (actor_id, session_id, plan);
                vec![Self::error_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "This `ofod` binary was built without the `target` feature and cannot execute local Target actions.",
                )]
            }
            #[cfg(feature = "target")]
            {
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
            }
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

            #[cfg(not(feature = "target"))]
            {
                let _ = (actor_id, cancel);
                vec![Self::error_frame(
                    Vec::new(),
                    pb::ErrorCode::Denied,
                    "This `ofod` binary was built without the `target` feature and cannot cancel local Target actions.",
                )]
            }
            #[cfg(feature = "target")]
            {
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
            }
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

            #[cfg(not(feature = "target"))]
            {
                let _ = (actor_id, reply);
                vec![Self::error_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "This `ofod` binary was built without the `target` feature and cannot execute local Target actions.",
                )]
            }
            #[cfg(feature = "target")]
            {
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
            }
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

#[cfg(feature = "target")]
fn default_self_grant() -> ControllerGrant {
    ControllerGrant {
        max_tier: Tier::Disruptive,
        allowed_capabilities: CapabilityId::ALL.iter().copied().collect(),
        allow_kill: true,
    }
}

fn default_data_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join("Library/Application Support/ofo");
    }
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
        return PathBuf::from(xdg).join("ofo");
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join(".local/share/ofo");
    }
    PathBuf::from(".ofo")
}

#[cfg(feature = "target")]
struct OfodOtpVerifier {
    node: Arc<OfoNode>,
    secrets: Arc<SecretStore>,
}

#[cfg(feature = "target")]
impl OtpVerifier for OfodOtpVerifier {
    fn verify_standard_otp(&self, controller: &NodeId, otp: &str) -> Result<(), OtpError> {
        let Some(target_db) = self.node.target_db() else {
            return Err(OtpError::Unavailable);
        };
        let now_boot = boottime_now_ms();
        let state = target_db
            .get_otp_state(controller)
            .map_err(|_| OtpError::Unavailable)?;
        if state.manual_unlock_required
            || state
                .locked_until_boottime_ms
                .is_some_and(|until| now_boot < until)
        {
            return Err(OtpError::LockedOut);
        }
        let secret = self
            .secrets
            .secret_for(controller)
            .map_err(|_| OtpError::Unavailable)?
            .ok_or(OtpError::Unavailable)?;
        let Some(step) = verify_totp_code(&secret, otp, current_unix_secs()) else {
            let record = target_db
                .record_otp_failure(controller, now_boot)
                .map_err(|_| OtpError::Unavailable)?;
            if record.manual_unlock_required
                || record
                    .locked_until_boottime_ms
                    .is_some_and(|until| now_boot < until)
            {
                return Err(OtpError::LockedOut);
            }
            return Err(OtpError::BadOtp);
        };
        match target_db.record_otp_success(controller, step) {
            Ok(()) => Ok(()),
            Err(NodeError::InvalidArgument(_)) => {
                let record = target_db
                    .record_otp_failure(controller, now_boot)
                    .map_err(|_| OtpError::Unavailable)?;
                if record.manual_unlock_required
                    || record
                        .locked_until_boottime_ms
                        .is_some_and(|until| now_boot < until)
                {
                    Err(OtpError::LockedOut)
                } else {
                    Err(OtpError::BadOtp)
                }
            }
            Err(_) => Err(OtpError::Unavailable),
        }
    }

    fn verify_elevated_otp(&self, _controller: &NodeId, _otp: &str) -> Result<(), OtpError> {
        Err(OtpError::Unavailable)
    }
}

struct OfodRuntime {
    inner: OfoNodeRuntime,
    #[cfg(feature = "target")]
    otp_store: Option<Arc<SecretStore>>,
    warm_cache: Option<Arc<WarmDiscoveryCache>>,
    negative_cache: Option<Arc<NegativeEndpointCache>>,
    discovery_observer: Option<Arc<OfodDiscoveryObserver>>,
}

impl NodeRuntime for OfodRuntime {
    fn node(&self) -> &OfoNode {
        self.inner.node()
    }

    fn command_handler(&self) -> &dyn LocalCommandHandler {
        self.inner.command_handler()
    }

    fn pairing_handler(&self) -> &dyn PairingHandler {
        self.inner.pairing_handler()
    }

    fn local_auth(&self) -> &dyn FreshLocalAuth {
        self.inner.local_auth()
    }

    fn discovery_observer(&self) -> &dyn DiscoveryObserver {
        self.inner.discovery_observer()
    }

    fn warm_cache(&self) -> Option<Arc<WarmDiscoveryCache>> {
        self.warm_cache.clone()
    }

    fn negative_cache(&self) -> Option<Arc<NegativeEndpointCache>> {
        self.negative_cache.clone()
    }

    fn is_otp_enrolled(&self, controller_node_id: &[u8; 32]) -> bool {
        #[cfg(feature = "target")]
        {
            self.otp_store
                .as_ref()
                .and_then(|s| s.is_enrolled(controller_node_id).ok())
                .unwrap_or(false)
        }
        #[cfg(not(feature = "target"))]
        {
            let _ = controller_node_id;
            false
        }
    }

    fn mdns_label(&self) -> Option<String> {
        self.discovery_observer.as_ref().and_then(|o| {
            o.advertiser
                .lock()
                .ok()
                .and_then(|g| g.as_ref().and_then(|a| a.advertised_instance()))
        })
    }

    fn remove_controller_otp(&self, controller_node_id: &[u8; 32]) -> Result<(), NodeError> {
        #[cfg(feature = "target")]
        if let Some(store) = &self.otp_store {
            store.remove(controller_node_id).map_err(|e| {
                NodeError::InvalidArgument(format!("failed to remove OTP secret: {e}"))
            })?;
        }
        #[cfg(not(feature = "target"))]
        let _ = controller_node_id;
        Ok(())
    }

    fn enroll_otp(&self, controller_id: &str) -> Result<OtpEnrollmentInfo, NodeError> {
        #[cfg(not(feature = "target"))]
        {
            let _ = controller_id;
            Err(NodeError::InvalidArgument(
                "This `ofod` binary was built without the `target` feature; OTP enrollment requires Target or Dual node mode."
                    .into(),
            ))
        }
        #[cfg(feature = "target")]
        {
            let Some(store) = &self.otp_store else {
                return Err(NodeError::InvalidArgument(
                    "OTP enrollment requires Target or Dual node mode.".into(),
                ));
            };
            let Some(tdb) = self.node().target_db() else {
                return Err(NodeError::InvalidArgument(
                    "OTP enrollment requires Target or Dual node mode.".into(),
                ));
            };
            let trimmed = controller_id.trim();
            let peer = tdb
                .list_paired_controllers(false)?
                .into_iter()
                .find(|c| {
                    let hex_id: String = c
                        .controller_node_id
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect();
                    c.display_id == trimmed || hex_id == trimmed
                })
                .ok_or_else(|| {
                    NodeError::InvalidArgument(format!("Unknown trusted controller `{trimmed}`."))
                })?;
            let enrolled = store
                .enroll(&peer.controller_node_id, &peer.display_id)
                .map_err(NodeError::Ipc)?;
            let controller_node_id_hex: String = peer
                .controller_node_id
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            Ok(OtpEnrollmentInfo {
                controller_display_id: enrolled.controller_display_id,
                controller_node_id_hex,
                secret_base32: enrolled.secret_base32,
                otpauth_uri: enrolled.otpauth_uri,
            })
        }
    }
}

#[cfg(feature = "target")]
fn build_local_target_engine(
    node: &Arc<OfoNode>,
    otp_store: &Arc<SecretStore>,
) -> Arc<TargetEngine> {
    let node_id = *node.identity().node_id();
    let allowlists = Arc::new(AllowlistConfig::default());
    let polkit = Arc::new(DefaultPolkitChecker::default());
    #[allow(unused_mut)]
    let mut adapters = AdapterRegistry::new(ProcessExecutor::new(), allowlists, polkit);
    #[cfg(feature = "cpal-ring")]
    {
        adapters = adapters.with_device_ring_hook(Arc::new(ring::CpalDeviceRinger::new()));
    }

    let mut policy = TargetPolicy::new();
    policy.set_grant(node_id, default_self_grant());
    if let Some(target_db) = node.target_db() {
        match target_db.node_state() {
            Ok(state) => policy.set_remote_control_killed(state.killed),
            Err(_) => policy.set_remote_control_killed(true),
        }
    }

    let verifier = Arc::new(OfodOtpVerifier {
        node: Arc::clone(node),
        secrets: Arc::clone(otp_store),
    });

    Arc::new(
        TargetEngine::new(node_id, adapters)
            .with_policy(policy)
            .with_otp_verifier(verifier),
    )
}

#[derive(Default)]
struct OfodDiscoveryObserver {
    listening_port: std::sync::Mutex<Option<u16>>,
    advertiser: std::sync::Mutex<Option<Arc<MdnsAdvertiser>>>,
    warm_cache: Option<Arc<WarmDiscoveryCache>>,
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

    fn discovered_endpoints(&self) -> Vec<String> {
        let Some(cache) = &self.warm_cache else {
            return Vec::new();
        };
        cache
            .candidates()
            .into_iter()
            .map(|ep| {
                let state = if ep.pairing_open { "open" } else { "closed" };
                format!("{}|{}|{state}", ep.addr, ep.ephemeral_label)
            })
            .collect()
    }

    fn on_discovery_key_rotated(&self, new_key: zeroize::Zeroizing<[u8; 32]>) {
        let adv = self
            .advertiser
            .lock()
            .expect("advertiser mutex poisoned")
            .clone();
        if let Some(adv) = adv
            && let Err(err) = adv.rotate_identity(new_key)
        {
            eprintln!("ofo mdns: failed to rotate ephemeral label on revocation: {err}");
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

    if mode.has_controller() && !cfg!(feature = "controller") {
        return Err(
            "This `ofod` binary was built without the `controller` feature; pass `--mode target` or rebuild with `--features controller`."
                .into(),
        );
    }
    if mode.has_target() && !cfg!(feature = "target") {
        return Err(
            "This `ofod` binary was built without the `target` feature; pass `--mode controller` or rebuild with `--features target`."
                .into(),
        );
    }

    if let Err(err) =
        ofo_keyring::register_default_desktop_envelope("org.ofo.ofod", "secret-envelope")
    {
        eprintln!(
            "ofod warning: OS keyring unavailable ({err}); falling back to owner-only 0600 storage."
        );
    }
    struct KeyringNodeEnvelope(Arc<dyn ofo_keyring::SecretEnvelope>);
    impl libofo_node::NodeKeyEnvelope for KeyringNodeEnvelope {
        fn wrap(&self, plaintext: &[u8]) -> Result<Vec<u8>, String> {
            self.0.wrap(plaintext)
        }
        fn unwrap(&self, ciphertext: &[u8]) -> Result<ofo_keyring::Zeroizing<Vec<u8>>, String> {
            self.0.unwrap(ciphertext)
        }
    }
    struct KeyringAuditTipAnchor {
        tip: ofo_keyring::KeyringSecretSlot,
        marker_path: std::path::PathBuf,
        reached: std::sync::atomic::AtomicBool,
    }
    impl KeyringAuditTipAnchor {
        fn mark_reached(&self) {
            if !self.reached.swap(true, std::sync::atomic::Ordering::SeqCst) {
                let _ = std::fs::write(&self.marker_path, b"1");
            }
        }
    }
    impl libofo_node::AuditTipAnchor for KeyringAuditTipAnchor {
        fn load(&self) -> libofo_node::AnchorLoad {
            match self.tip.load() {
                ofo_keyring::SlotLoad::NotFound => {
                    self.mark_reached();
                    libofo_node::AnchorLoad::NotFound
                }
                ofo_keyring::SlotLoad::Unavailable(reason) => {
                    libofo_node::AnchorLoad::Unavailable(reason)
                }
                ofo_keyring::SlotLoad::Found(bytes) => {
                    self.mark_reached();
                    if bytes.len() != 40 {
                        return libofo_node::AnchorLoad::Corrupt(format!(
                            "OS keyring audit tip has invalid length {} (expected 40)",
                            bytes.len()
                        ));
                    }
                    let mut seq_bytes = [0u8; 8];
                    seq_bytes.copy_from_slice(&bytes[..8]);
                    let mut hash = [0u8; 32];
                    hash.copy_from_slice(&bytes[8..40]);
                    libofo_node::AnchorLoad::Found(libofo_node::AuditTipAnchorState {
                        tip_seq: u64::from_be_bytes(seq_bytes),
                        tip_hash: hash,
                    })
                }
            }
        }
        fn store(
            &self,
            state: &libofo_node::AuditTipAnchorState,
        ) -> Result<(), libofo_node::NodeError> {
            let mut buf = [0u8; 40];
            buf[..8].copy_from_slice(&state.tip_seq.to_be_bytes());
            buf[8..40].copy_from_slice(&state.tip_hash);
            self.tip
                .store(&buf)
                .map_err(libofo_node::NodeError::AuditAnchorUnavailable)?;
            self.mark_reached();
            Ok(())
        }
        fn is_persistent(&self) -> bool {
            self.reached.load(std::sync::atomic::Ordering::SeqCst) || self.marker_path.exists()
        }
    }
    let node_envelope: Option<Arc<dyn libofo_node::NodeKeyEnvelope>> =
        ofo_keyring::default_envelope()
            .map(|e| Arc::new(KeyringNodeEnvelope(e)) as Arc<dyn libofo_node::NodeKeyEnvelope>);
    // Desktop always uses the node-scoped OS keyring anchor (no file fallback).
    let marker_path = data_dir.join("audit.anchor.enabled");
    let anchor_for_node: libofo_node::AuditAnchorFactory = Box::new(move |display_id: &str| {
        Arc::new(KeyringAuditTipAnchor {
            tip: ofo_keyring::KeyringSecretSlot::for_node_audit_tip("org.ofo.ofod", display_id),
            marker_path,
            reached: std::sync::atomic::AtomicBool::new(false),
        }) as Arc<dyn libofo_node::AuditTipAnchor>
    });
    let node = Arc::new(OfoNode::open_with_envelope_and_anchor_for_node(
        &data_dir,
        mode,
        node_envelope,
        Some(anchor_for_node),
    )?);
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
        #[cfg(feature = "bluer")]
        ble::spawn_ble_scanner(Arc::clone(&warm), shutdown_rx.clone());
        (Some(warm), Some(neg), browser)
    } else {
        (None, None, None)
    };

    let discovery_observer = Arc::new(OfodDiscoveryObserver {
        listening_port: std::sync::Mutex::new(None),
        advertiser: std::sync::Mutex::new(None),
        warm_cache: warm_cache.clone(),
    });
    #[cfg(feature = "target")]
    let (otp_store, engine) = if mode.has_target() {
        let store = Arc::new(ofo_keyring::open_secret_store(&data_dir).map_err(NodeError::Ipc)?);
        let eng = build_local_target_engine(&node, &store);
        (Some(store), Some(eng))
    } else {
        (None, None)
    };
    let handler = Arc::new(OfodCommandHandler::new(
        Arc::clone(&node),
        #[cfg(feature = "target")]
        engine,
        warm_cache.clone(),
        negative_cache.clone(),
    ));
    #[cfg(feature = "target")]
    handler.sync_policy_from_db();

    let (runtime, pairing_coord): (Arc<dyn NodeRuntime>, Option<Arc<PairingCoordinator>>) =
        if mode.has_target() {
            let coord = Arc::new(PairingCoordinator::new(Arc::clone(&node)));
            let inner = OfoNodeRuntime::builder(node)
                .with_command_handler(handler)
                .with_pairing_handler(Arc::clone(&coord) as _)
                .with_local_auth(local_auth)
                .with_discovery_observer(Arc::clone(&discovery_observer) as _)
                .build();
            let rt: Arc<dyn NodeRuntime> = Arc::new(OfodRuntime {
                inner,
                #[cfg(feature = "target")]
                otp_store,
                warm_cache,
                negative_cache,
                discovery_observer: Some(Arc::clone(&discovery_observer)),
            });
            (rt, Some(coord))
        } else {
            let inner = OfoNodeRuntime::builder(node)
                .with_command_handler(handler)
                .with_local_auth(local_auth)
                .build();
            let rt: Arc<dyn NodeRuntime> = Arc::new(OfodRuntime {
                inner,
                #[cfg(feature = "target")]
                otp_store: None,
                warm_cache,
                negative_cache,
                discovery_observer: None,
            });
            (rt, None)
        };

    let ipc_paths = resolve_ipc_socket_paths()?;
    let control_path = ipc_paths.control;
    let admin_path = ipc_paths.admin;

    let control_server = ControlServer::bind(&control_path, Arc::clone(&runtime))?;
    #[cfg(feature = "voice-sherpa")]
    let mut voice_configure_cb: Option<(bool, libofo_node::VoiceConfigureCallback)> = None;
    #[cfg(feature = "voice")]
    let control_server = if mode.has_controller() {
        let vc = Arc::new(tokio::sync::Mutex::new(libofo_node::VoiceController::new(
            true,
            Arc::new(libofo_node::BoottimeClockSource),
        )));
        #[cfg(feature = "voice-sherpa")]
        let (control_server, mic_capture_for_watchdog) = {
            let srv = control_server.with_voice(Arc::clone(&vc));
            let slots = srv.voice_slots();
            let mic_slot: Arc<std::sync::RwLock<Option<Arc<voice::CpalMicCapture>>>> =
                Arc::new(std::sync::RwLock::new(None));

            fn load_sherpa_into_slots(
                models_root: &Path,
                runtime: &Arc<dyn NodeRuntime>,
                vc: &Arc<tokio::sync::Mutex<libofo_node::VoiceController>>,
                slots: &libofo_node::ControlVoiceSlots,
                mic_slot: &Arc<std::sync::RwLock<Option<Arc<voice::CpalMicCapture>>>>,
                rt_handle: tokio::runtime::Handle,
            ) -> Result<String, String> {
                let node_id = *runtime.node().identity().node_id();
                let display_name = runtime.node().identity().display_id().to_owned();
                let extra_hotwords: Vec<String> = runtime
                    .node()
                    .controller_db()
                    .map(|db| {
                        let mut names: Vec<String> = db
                            .list_peers(false)
                            .unwrap_or_default()
                            .into_iter()
                            .map(|p| p.name)
                            .collect();
                        names.extend(
                            db.list_aliases()
                                .unwrap_or_default()
                                .into_iter()
                                .map(|a| a.alias),
                        );
                        names
                    })
                    .unwrap_or_default();
                let proc_impl = voice::SherpaVoiceStopProcessor::load(
                    models_root,
                    Arc::clone(runtime),
                    node_id,
                    display_name,
                    extra_hotwords,
                    runtime.node().settings().voice_num_threads as usize,
                )?;
                let vad = proc_impl.vad();
                let proc_arc: Arc<dyn libofo_node::VoiceStopProcessor> = Arc::new(proc_impl);
                let mic = Arc::new(
                    voice::CpalMicCapture::new().with_auto_stop(vad, Arc::clone(&proc_arc)),
                );
                struct OfodWakeWordHook {
                    models_root: PathBuf,
                    voice: Arc<tokio::sync::Mutex<libofo_node::VoiceController>>,
                    mic: Arc<voice::CpalMicCapture>,
                    kws_enabled: Arc<std::sync::atomic::AtomicBool>,
                    kws_paused: Arc<std::sync::atomic::AtomicBool>,
                    listener: std::sync::Mutex<Option<voice::KwsListenerHandle>>,
                    rt_handle: tokio::runtime::Handle,
                }
                impl libofo_node::VoiceWakeWordHook for OfodWakeWordHook {
                    fn set_wake_word(
                        &self,
                        enabled: bool,
                        wake_phrase: &str,
                    ) -> Result<bool, String> {
                        use std::sync::atomic::Ordering;
                        self.kws_enabled.store(enabled, Ordering::SeqCst);
                        if !enabled {
                            if let Ok(mut slot) = self.listener.lock()
                                && let Some(h) = slot.take()
                            {
                                h.stop();
                            }
                            return Ok(false);
                        }
                        let phrase = if wake_phrase.trim().is_empty() {
                            ofo_voice::DEFAULT_WAKE_PHRASE
                        } else {
                            wake_phrase.trim()
                        };
                        let vc = Arc::clone(&self.voice);
                        let mic = Arc::clone(&self.mic);
                        let rt = self.rt_handle.clone();
                        let handle = voice::SherpaVoiceStopProcessor::start_stt_kws_listener(
                            &self.models_root,
                            phrase,
                            Arc::clone(&self.kws_enabled),
                            Arc::clone(&self.kws_paused),
                            10,
                            move || {
                                let vc = Arc::clone(&vc);
                                let mic = Arc::clone(&mic);
                                rt.spawn(async move {
                                    if libofo_node::VoiceCaptureHook::start(
                                        &*mic,
                                        0,
                                        Arc::clone(&vc),
                                    )
                                    .is_ok()
                                    {
                                        vc.lock().await.emit_wake_detected();
                                    }
                                });
                            },
                        )?;
                        if let Ok(mut slot) = self.listener.lock()
                            && let Some(old) = slot.replace(handle)
                        {
                            old.stop();
                        }
                        Ok(true)
                    }
                }
                let wake_hook: Arc<dyn libofo_node::VoiceWakeWordHook> =
                    Arc::new(OfodWakeWordHook {
                        models_root: models_root.to_path_buf(),
                        voice: Arc::clone(vc),
                        mic: Arc::clone(&mic),
                        kws_enabled: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                        kws_paused: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                        listener: std::sync::Mutex::new(None),
                        rt_handle,
                    });
                if let Ok(mut s) = slots.processor.write() {
                    *s = Some(proc_arc);
                }
                if let Ok(mut s) = slots.capture.write() {
                    *s = Some(Arc::clone(&mic) as _);
                }
                if let Ok(mut s) = slots.wake_hook.write() {
                    *s = Some(wake_hook);
                }
                if let Ok(mut s) = mic_slot.write()
                    && let Some(old) = s.replace(mic)
                {
                    old.stop_any();
                }
                Ok("Voice models verified and loaded.".to_owned())
            }

            let rt_handle = tokio::runtime::Handle::current();
            let mut initial_configured = false;
            if let Some(models_root) = &args.models_root {
                match load_sherpa_into_slots(
                    models_root,
                    &runtime,
                    &vc,
                    &slots,
                    &mic_slot,
                    rt_handle.clone(),
                ) {
                    Ok(_) => initial_configured = true,
                    Err(err) => {
                        eprintln!(
                            "ofod warning: voice models/STT unavailable ({err}); voice.start will fail closed."
                        );
                    }
                }
            } else {
                eprintln!(
                    "ofod warning: --models-root not provided; voice.start will fail closed until configured."
                );
            }

            let cb_runtime = Arc::clone(&runtime);
            let cb_vc = Arc::clone(&vc);
            let cb_slots = slots;
            let cb_mic = Arc::clone(&mic_slot);
            voice_configure_cb = Some((
                initial_configured,
                Arc::new(move |models_root: &Path| {
                    if !models_root.is_dir() {
                        return Err("Voice models directory was not found.".to_owned());
                    }
                    load_sherpa_into_slots(
                        models_root,
                        &cb_runtime,
                        &cb_vc,
                        &cb_slots,
                        &cb_mic,
                        rt_handle.clone(),
                    )
                }),
            ));
            (srv, mic_slot)
        };
        #[cfg(not(feature = "voice-sherpa"))]
        let control_server = control_server.with_voice(Arc::clone(&vc));
        let vc_watchdog = Arc::clone(&vc);
        let mut watchdog_shutdown = shutdown_rx.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(std::time::Duration::from_millis(250));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    changed = watchdog_shutdown.changed() => {
                        if changed.is_err() || *watchdog_shutdown.borrow() {
                            #[cfg(feature = "voice-sherpa")]
                            if let Some(mic) = mic_capture_for_watchdog.read().ok().and_then(|g| g.clone()) {
                                mic.stop_any();
                            }
                            break;
                        }
                    }
                    _ = tick.tick() => {
                        let timed_out = vc_watchdog.lock().await.check_timeout();
                        #[cfg(feature = "voice-sherpa")]
                        if timed_out
                            && let Some(mic) = mic_capture_for_watchdog.read().ok().and_then(|g| g.clone())
                        {
                            mic.stop_any();
                        }
                        #[cfg(not(feature = "voice-sherpa"))]
                        let _ = timed_out;
                    }
                }
            }
        });
        control_server
    } else {
        control_server
    };
    #[allow(unused_mut)]
    let mut admin_server = AdminServer::bind(&admin_path, Arc::clone(&runtime))?;
    #[cfg(feature = "voice-sherpa")]
    if let Some((initial_configured, cb)) = voice_configure_cb {
        admin_server = admin_server.with_voice_configure(initial_configured, cb);
    }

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
        #[cfg(feature = "bluer")]
        if initial_visibility == Visibility::Discoverable {
            ble::spawn_ble_advertiser(listener.local_addr(), shutdown_rx.clone());
        }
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
            "ofod ready (node: {display_id}, mode: {:?}, lan: {addr}, control: {}, admin: {})",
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

#[cfg(all(test, feature = "controller", feature = "target"))]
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
                version: String::new(),
                platform: String::new(),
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
            version: String::new(),
            platform: String::new(),
        })
        .unwrap();
        tdb.set_controller_grant(
            &ctrl_id,
            "device.battery",
            GrantPolicy::Run,
            1_798_156_800_000,
        )
        .unwrap();

        let otp_store = Arc::new(SecretStore::open(&tgt_dir.0).unwrap());
        let tgt_engine = build_local_target_engine(&tgt_node, &otp_store);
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
        let listener =
            TargetTcpListener::bind(tgt_rt, IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), Some(0))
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
            discovery_tag: None,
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
