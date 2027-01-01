//! Embedded `LocalCommandHandler` adapting `ofod`'s local-Target + remote-forwarding handler
//! for the in-process mobile FFI runtime.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use anyhow::{Result, anyhow};
use libofo_node::{
    BoottimeClockSource, BoxFuture, CommandContext, ControllerSession, ControllerSessionConfig,
    DefaultCommandHandler, GrantPolicy, HappyEyeballsConfig, LocalCommandHandler, NodeError,
    OfoNode, TransportError, boottime_now_ms, open_session_happy_eyeballs,
};
use ofo_catalog::{CapabilityId, Tier};
use ofo_proto::pb;
use ofo_target::{
    ControllerGrant as TargetControllerGrant, OtpVerifier, TargetEngine, TargetPolicy,
    TargetResponse,
};

const MAX_TRACKED_REMOTE_CORRELATIONS: usize = 512;

#[derive(Clone)]
pub enum ChallengeTarget {
    Local,
    Remote([u8; 32]),
}

#[derive(Clone)]
pub struct PendingChallenge {
    pub target: ChallengeTarget,
    pub kind: pb::ChallengeKind,
}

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

    fn get(&self, key: &[u8]) -> Option<[u8; 32]> {
        self.map.get(key).copied()
    }
}

pub struct EmbeddedCommandHandler {
    node: Arc<OfoNode>,
    engine: Option<Arc<TargetEngine>>,
    warm_cache: Option<Arc<libofo_node::WarmDiscoveryCache>>,
    negative_cache: Option<Arc<libofo_node::NegativeEndpointCache>>,
    pending_challenges: Arc<Mutex<HashMap<[u8; 16], PendingChallenge>>>,
    recent_remote_requests: Mutex<BoundedPeerMap>,
}

impl EmbeddedCommandHandler {
    pub fn new(
        node: Arc<OfoNode>,
        engine: Option<Arc<TargetEngine>>,
        warm_cache: Option<Arc<libofo_node::WarmDiscoveryCache>>,
        negative_cache: Option<Arc<libofo_node::NegativeEndpointCache>>,
        pending_challenges: Arc<Mutex<HashMap<[u8; 16], PendingChallenge>>>,
    ) -> Self {
        Self {
            node,
            engine,
            warm_cache,
            negative_cache,
            pending_challenges,
            recent_remote_requests: Mutex::new(BoundedPeerMap::default()),
        }
    }

    fn actor_node_id(&self, ctx: &CommandContext) -> [u8; 32] {
        ctx.authenticated_source_node
            .unwrap_or(*self.node.identity().node_id())
    }

    /// Synchronizes the `target.db` kill latch and active grants into `TargetEngine::policy()`.
    pub fn sync_policy_from_db(&self) {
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
        let mut per_controller: HashMap<[u8; 32], TargetControllerGrant> = HashMap::new();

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
                    .or_insert_with(|| TargetControllerGrant {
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
    ) -> Result<()> {
        let digest = *blake3::hash(capability.as_bytes()).as_bytes();
        let actor_mode = if actor_node_id == *self.node.identity().node_id() {
            "controller"
        } else {
            "target"
        };
        self.node
            .audit_db()
            .append_with_mode(
                actor_node_id,
                actor_mode,
                capability,
                status_code,
                digest,
                boottime_now_ms(),
            )
            .map(|_| ())
            .map_err(|e| anyhow!("Audit logging failed: {e}"))
    }

    fn response_status_code(resp: &TargetResponse) -> u32 {
        match resp {
            TargetResponse::Result(r) => r.status as u32,
            TargetResponse::ConfirmationRequest(_) => 100,
            TargetResponse::Error(e) => 1_000 + e.code as u32,
        }
    }

    pub(crate) fn frame_status_code(frame: &pb::Frame) -> u32 {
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

    pub(crate) fn error_frame(
        req_id: Vec<u8>,
        code: pb::ErrorCode,
        msg: impl Into<String>,
    ) -> pb::Frame {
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
            TransportError::PermissionDeniedLocalNetwork { .. } => pb::ErrorCode::Denied,
            _ => pb::ErrorCode::Unspecified,
        };
        Self::error_frame(req_id, code, err.to_string())
    }

    fn record_challenge(&self, frame: &pb::Frame, target: ChallengeTarget) {
        if let Some(pb::frame::Body::ConfirmationRequest(req)) = &frame.body
            && let Ok(id) = <[u8; 16]>::try_from(req.challenge_id.as_slice())
        {
            let kind =
                pb::ChallengeKind::try_from(req.kind).unwrap_or(pb::ChallengeKind::Unspecified);
            self.pending_challenges
                .lock()
                .expect("pending challenges mutex poisoned")
                .insert(id, PendingChallenge { target, kind });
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
    ) -> Result<ControllerSession, TransportError> {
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
                    self.record_challenge(&f, ChallengeTarget::Remote(peer_id));
                    f
                }
                Err(err) => Self::map_transport_error(req_id.clone(), err),
            },
            Err(err) => Self::map_transport_error(req_id.clone(), err),
        };
        let self_id = *self.node.identity().node_id();
        if let Err(err) = self.audit_outcome(self_id, &cap_name, Self::frame_status_code(&frame)) {
            return vec![Self::error_frame(
                req_id,
                pb::ErrorCode::Denied,
                err.to_string(),
            )];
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
                    self.record_challenge(&f, ChallengeTarget::Remote(peer_id));
                    f
                }
                Err(err) => Self::map_transport_error(req_id.clone(), err),
            },
            Err(err) => Self::map_transport_error(req_id.clone(), err),
        };
        let self_id = *self.node.identity().node_id();
        if let Err(err) = self.audit_outcome(self_id, "plan", Self::frame_status_code(&frame)) {
            return vec![Self::error_frame(
                req_id,
                pb::ErrorCode::Denied,
                err.to_string(),
            )];
        }
        vec![frame]
    }
}

pub(crate) fn default_self_grant() -> TargetControllerGrant {
    TargetControllerGrant {
        max_tier: Tier::Disruptive,
        allowed_capabilities: CapabilityId::ALL.iter().copied().collect(),
        allow_kill: true,
    }
}

pub(crate) fn build_target_engine(
    node: &OfoNode,
    data_dir: &std::path::Path,
    otp_verifier: Arc<dyn OtpVerifier>,
) -> Arc<TargetEngine> {
    use ofo_target::{
        AdapterRegistry, AllowlistConfig, DefaultPolkitChecker, ProcessExecutor, SystemPaths,
    };

    let node_id = *node.identity().node_id();
    let allowlists = Arc::new(AllowlistConfig::default());
    let polkit = Arc::new(DefaultPolkitChecker::default());
    let mut sys_paths = SystemPaths::default();
    if cfg!(target_os = "android") {
        sys_paths.disk_stat_path = data_dir.to_path_buf();
    }
    let mut adapters = AdapterRegistry::new(ProcessExecutor::new(), allowlists, polkit)
        .with_system_paths(sys_paths);
    if let Some(ring_hook) = crate::native::device_ring_hook() {
        adapters = adapters.with_device_ring_hook(ring_hook);
    }
    if let Some(audio_media_hook) = crate::native::audio_media_hook() {
        adapters = adapters.with_audio_media_hook(audio_media_hook);
    }
    let mut policy = TargetPolicy::new();
    policy.set_grant(node_id, default_self_grant());
    if let Some(tdb) = node.target_db() {
        match tdb.node_state() {
            Ok(state) => policy.set_remote_control_killed(state.killed),
            Err(_) => policy.set_remote_control_killed(true),
        }
    }
    Arc::new(
        TargetEngine::new(node_id, adapters)
            .with_policy(policy)
            .with_otp_verifier(otp_verifier),
    )
}

impl LocalCommandHandler for EmbeddedCommandHandler {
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
                DefaultCommandHandler::new(node)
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
            let killed = cap_name == "control.kill"
                && matches!(
                    &resp,
                    TargetResponse::Result(r)
                        if r.status == pb::Status::Killed as i32
                            || r.status == pb::Status::KillPendingNonInterruptible as i32
                );
            let persisted = !killed
                || self
                    .node
                    .target_db()
                    .is_none_or(|db| db.set_killed(true, Some(boottime_now_ms())).is_ok());

            let audited =
                self.audit_outcome(actor_id, &cap_name, Self::response_status_code(&resp));
            if !killed && let Err(err) = &audited {
                return vec![Self::error_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    err.to_string(),
                )];
            }
            let mut frame = Self::to_frame(resp);
            if killed && let Some(pb::frame::Body::Result(result)) = &mut frame.body {
                for (name, ok) in [
                    ("kill_persisted", persisted),
                    ("audit_recorded", audited.is_ok()),
                ] {
                    if !ok {
                        result.values.push(pb::Arg {
                            name: name.into(),
                            value: Some(pb::arg::Value::BoolValue(false)),
                        });
                    }
                }
            }
            self.record_challenge(&frame, ChallengeTarget::Local);
            vec![frame]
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
                return vec![Self::error_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    err.to_string(),
                )];
            }
            let frame = Self::to_frame(resp);
            self.record_challenge(&frame, ChallengeTarget::Local);
            vec![frame]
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
                        return vec![Self::error_frame(
                            Vec::new(),
                            pb::ErrorCode::Denied,
                            err.to_string(),
                        )];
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
                return vec![Self::error_frame(
                    Vec::new(),
                    pb::ErrorCode::Denied,
                    err.to_string(),
                )];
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
        let approved = reply.approved;
        let is_remote_source = ctx.authenticated_source_node.is_some();
        Box::pin(async move {
            let challenge_id: Option<[u8; 16]> = reply.challenge_id.as_slice().try_into().ok();

            if !is_remote_source {
                let remote_peer = challenge_id.and_then(|id| {
                    self.pending_challenges
                        .lock()
                        .expect("pending challenges mutex poisoned")
                        .get(&id)
                        .and_then(|entry| match entry.target {
                            ChallengeTarget::Remote(peer_id) => Some(peer_id),
                            ChallengeTarget::Local => None,
                        })
                });
                if let Some(peer_id) = remote_peer {
                    let frame = match self.open_peer_session(&peer_id).await {
                        Ok(mut sess) => match sess.send_confirmation_reply(reply).await {
                            Ok(f) => f,
                            Err(err) => Self::map_transport_error(req_id.clone(), err),
                        },
                        Err(err) => Self::map_transport_error(req_id.clone(), err),
                    };
                    let keep_for_retry = approved
                        && matches!(
                            &frame.body,
                            Some(pb::frame::Body::Error(err))
                                if err.code == pb::ErrorCode::BadOtp as i32
                        );
                    if !keep_for_retry && let Some(id) = challenge_id {
                        self.pending_challenges
                            .lock()
                            .expect("pending challenges mutex poisoned")
                            .remove(&id);
                    }
                    let self_id = *self.node.identity().node_id();
                    if let Err(err) = self.audit_outcome(
                        self_id,
                        "confirmation.reply",
                        Self::frame_status_code(&frame),
                    ) {
                        return vec![Self::error_frame(
                            req_id,
                            pb::ErrorCode::Denied,
                            err.to_string(),
                        )];
                    }
                    return vec![frame];
                }
            }

            let Some(engine) = &self.engine else {
                if let Some(id) = challenge_id {
                    self.pending_challenges
                        .lock()
                        .expect("pending challenges mutex poisoned")
                        .remove(&id);
                }
                return vec![Self::error_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "This node is running in controller-only mode and cannot execute local Target actions.",
                )];
            };

            self.sync_policy_from_db();
            let resp = engine.handle_confirmation_reply(actor_id, reply).await;
            let keep_for_retry = approved
                && matches!(
                    &resp,
                    TargetResponse::Error(err) if err.code == pb::ErrorCode::BadOtp as i32
                );
            if !keep_for_retry && let Some(id) = challenge_id {
                self.pending_challenges
                    .lock()
                    .expect("pending challenges mutex poisoned")
                    .remove(&id);
            }
            if let Err(err) = self.audit_outcome(
                actor_id,
                "confirmation.reply",
                Self::response_status_code(&resp),
            ) {
                return vec![Self::error_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    err.to_string(),
                )];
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
