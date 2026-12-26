//! `ofod`: desktop daemon wrapping `libofo_node` and `ofo-target::TargetEngine`
//! over split `0600` local IPC sockets.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use clap::{Parser, ValueEnum};
use libofo_node::{
    ADMIN_SOCK_NAME, AdminServer, BoxFuture, CONTROL_SOCK_NAME, CommandContext, ControlServer,
    GrantPolicy, LocalCommandHandler, NodeError, NodeMode, NodeRuntime, OfoNode, OfoNodeRuntime,
    PolkitLocalAuth, SameUidLocalAuth, boottime_now_ms,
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
}

struct TargetEngineCommandHandler {
    node: Arc<OfoNode>,
    engine: Arc<TargetEngine>,
}

impl TargetEngineCommandHandler {
    fn new(node: Arc<OfoNode>, engine: Arc<TargetEngine>) -> Self {
        Self { node, engine }
    }

    /// Synchronizes `target.db` kill-latch and per-Controller grants into `TargetEngine::policy()`.
    fn sync_policy_from_db(&self) {
        let Some(target_db) = self.node.target_db() else {
            return;
        };
        let mut policy = self.engine.policy().lock().expect("policy mutex poisoned");

        if let Ok(state) = target_db.node_state() {
            policy.set_remote_control_killed(state.killed);
        }

        if let Ok(records) = target_db.list_controller_grants(None) {
            let mut per_controller: HashMap<[u8; 32], ControllerGrant> = HashMap::new();
            for rec in records {
                if rec.policy == GrantPolicy::Off {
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

            let self_id = *self.node.identity().node_id();
            if let std::collections::hash_map::Entry::Vacant(v) = per_controller.entry(self_id) {
                v.insert(default_self_grant());
            }

            for (cid, grant) in per_controller {
                policy.set_grant(cid, grant);
            }
        }
    }

    fn audit_outcome(&self, capability: &str, status_code: u32) -> Result<(), String> {
        let digest = *blake3::hash(capability.as_bytes()).as_bytes();
        self.node
            .audit_db()
            .append(
                *self.node.identity().node_id(),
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

    fn to_frame(resp: TargetResponse) -> pb::Frame {
        pb::Frame {
            freshness_token: None,
            body: Some(resp.into_frame_body()),
        }
    }

    fn audit_error_frame(req_id: Vec<u8>, msg: String) -> pb::Frame {
        pb::Frame {
            freshness_token: None,
            body: Some(pb::frame::Body::Error(pb::Error {
                request_id: req_id,
                code: pb::ErrorCode::Denied as i32,
                message: msg,
            })),
        }
    }
}

impl LocalCommandHandler for TargetEngineCommandHandler {
    fn capability_list(&self) -> BoxFuture<'_, Result<pb::CapabilityList, NodeError>> {
        let (list, _) = self.engine.build_manifest();
        Box::pin(async move { Ok(list) })
    }

    fn issue_freshness_token(
        &self,
        _ctx: CommandContext,
    ) -> BoxFuture<'_, Result<[u8; 16], NodeError>> {
        let node_id = *self.node.identity().node_id();
        Box::pin(async move {
            self.engine
                .issue_freshness_token(node_id)
                .map_err(|err| NodeError::InvalidArgument(err.message))
        })
    }

    fn handle_command(
        &self,
        _ctx: CommandContext,
        cmd: pb::Command,
    ) -> BoxFuture<'_, Vec<pb::Frame>> {
        let node_id = *self.node.identity().node_id();
        let cap_name = cmd.capability.clone();
        let req_id = cmd.meta.as_ref().map(|m| m.id.clone()).unwrap_or_default();
        Box::pin(async move {
            self.sync_policy_from_db();

            let resp = self.engine.handle_command(node_id, cmd).await;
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

            if let Err(err) = self.audit_outcome(&cap_name, Self::response_status_code(&resp)) {
                return vec![Self::audit_error_frame(req_id, err)];
            }
            vec![Self::to_frame(resp)]
        })
    }

    fn handle_plan(&self, _ctx: CommandContext, plan: pb::Plan) -> BoxFuture<'_, Vec<pb::Frame>> {
        let node_id = *self.node.identity().node_id();
        let req_id = plan.meta.as_ref().map(|m| m.id.clone()).unwrap_or_default();
        Box::pin(async move {
            self.sync_policy_from_db();
            let resp = self.engine.handle_plan(node_id, plan).await;
            if let Err(err) = self.audit_outcome("plan", Self::response_status_code(&resp)) {
                return vec![Self::audit_error_frame(req_id, err)];
            }
            vec![Self::to_frame(resp)]
        })
    }

    fn handle_cancel(
        &self,
        _ctx: CommandContext,
        cancel: pb::Cancel,
    ) -> BoxFuture<'_, Vec<pb::Frame>> {
        let node_id = *self.node.identity().node_id();
        Box::pin(async move {
            let cancelled = self.engine.handle_cancel(node_id, cancel);
            if let Err(err) = self.audit_outcome("control.cancel", pb::Status::Cancelled as u32) {
                return vec![Self::audit_error_frame(Vec::new(), err)];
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
        _ctx: CommandContext,
        reply: pb::ConfirmationReply,
    ) -> BoxFuture<'_, Vec<pb::Frame>> {
        let node_id = *self.node.identity().node_id();
        let req_id = reply.challenge_id.clone();
        Box::pin(async move {
            self.sync_policy_from_db();
            let resp = self.engine.handle_confirmation_reply(node_id, reply).await;
            if let Err(err) =
                self.audit_outcome("confirmation.reply", Self::response_status_code(&resp))
            {
                return vec![Self::audit_error_frame(req_id, err)];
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

    let runtime: Arc<dyn NodeRuntime> = if mode.has_target() {
        let engine = build_local_target_engine(&node);
        let handler = Arc::new(TargetEngineCommandHandler::new(Arc::clone(&node), engine));
        handler.sync_policy_from_db();
        Arc::new(
            OfoNodeRuntime::builder(node)
                .with_command_handler(handler)
                .with_local_auth(local_auth)
                .build(),
        )
    } else {
        Arc::new(
            OfoNodeRuntime::builder(node)
                .with_local_auth(local_auth)
                .build(),
        )
    };

    let control_path = data_dir.join(CONTROL_SOCK_NAME);
    let admin_path = data_dir.join(ADMIN_SOCK_NAME);

    let control_server = ControlServer::bind(&control_path, Arc::clone(&runtime))?;
    let admin_server = AdminServer::bind(&admin_path, Arc::clone(&runtime))?;

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let control_task = tokio::spawn(control_server.serve(shutdown_rx.clone()));
    let admin_task = tokio::spawn(admin_server.serve(shutdown_rx));

    eprintln!(
        "ofod ready (node {display_id}, mode {:?}, control: {}, admin: {})",
        mode,
        control_path.display(),
        admin_path.display()
    );

    wait_for_shutdown().await;
    let _ = shutdown_tx.send(true);

    let _ = control_task.await;
    let _ = admin_task.await;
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
