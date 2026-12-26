//! Node runtime coordinator, strict role gating, and `ofo-controller`/`ofo-target` hooks.

use std::fs::{self, File, OpenOptions};
use std::future::Future;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;

use ofo_catalog::{ExecutionPlane, Platform, build_proto_manifest, validate_builtin_command};
use ofo_proto::{HandshakePattern, pb};
use rustix::fs::{FlockOperation, flock};
use rustix::process::geteuid;

use crate::clock::boottime_now_ms;
use crate::db::{AuditDb, ControllerDb, TargetDb};
use crate::error::NodeError;
use crate::identity::{Keystore, NodeIdentity, ensure_secure_dir};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

const LOCKFILE_NAME: &str = "ofod.lock";

/// Operating role of a Node (`controller`, `target`, or `dual`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeMode {
    Controller,
    Target,
    Dual,
}

impl NodeMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Controller => "controller",
            Self::Target => "target",
            Self::Dual => "dual",
        }
    }

    pub fn parse(s: &str) -> Result<Self, NodeError> {
        match s {
            "controller" => Ok(Self::Controller),
            "target" => Ok(Self::Target),
            "dual" => Ok(Self::Dual),
            other => Err(NodeError::InvalidArgument(format!(
                "unknown mode `{other}` (expected controller, target, or dual)"
            ))),
        }
    }

    pub const fn has_controller(self) -> bool {
        matches!(self, Self::Controller | Self::Dual)
    }

    pub const fn has_target(self) -> bool {
        matches!(self, Self::Target | Self::Dual)
    }
}

/// Exclusive advisory lock preventing two `ofod` processes from sharing a data directory.
pub struct NodeLock {
    _file: File,
    path: PathBuf,
}

impl NodeLock {
    pub fn acquire(data_dir: &Path) -> Result<Self, NodeError> {
        ensure_secure_dir(data_dir)?;
        let path = data_dir.join(LOCKFILE_NAME);
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(&path)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;

        flock(&file, FlockOperation::NonBlockingLockExclusive).map_err(|_| {
            NodeError::AlreadyRunning(format!("another ofod instance holds {}", path.display()))
        })?;

        Ok(Self { _file: file, path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Core node state: static cryptographic identity + role-gated SQLite databases.
pub struct OfoNode {
    mode: NodeMode,
    data_dir: PathBuf,
    identity: NodeIdentity,
    controller_db: Option<ControllerDb>,
    target_db: Option<TargetDb>,
    audit_db: AuditDb,
}

impl std::fmt::Debug for OfoNode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OfoNode")
            .field("mode", &self.mode)
            .field("data_dir", &self.data_dir)
            .field("display_id", &self.identity.display_id())
            .finish()
    }
}

impl OfoNode {
    /// Opens a Node for `data_dir` enforcing strict role gating:
    /// - `Controller`: opens `controller.db` and `audit.db`.
    /// - `Target`: opens `target.db` and `audit.db`.
    /// - `Dual`: opens all three separate databases.
    pub fn open(data_dir: impl AsRef<Path>, mode: NodeMode) -> Result<Self, NodeError> {
        let data_dir = data_dir.as_ref().to_path_buf();
        ensure_secure_dir(&data_dir)?;

        let keystore = Keystore::for_data_dir(&data_dir);
        let identity = keystore.load_or_generate()?;

        let controller_db = if mode.has_controller() {
            Some(ControllerDb::open(&data_dir.join("controller.db"))?)
        } else {
            None
        };

        let target_db = if mode.has_target() {
            Some(TargetDb::open(&data_dir.join("target.db"))?)
        } else {
            None
        };

        let audit_db = AuditDb::open(&data_dir.join("audit.db"))?;

        Ok(Self {
            mode,
            data_dir,
            identity,
            controller_db,
            target_db,
            audit_db,
        })
    }

    pub const fn mode(&self) -> NodeMode {
        self.mode
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub const fn identity(&self) -> &NodeIdentity {
        &self.identity
    }

    pub fn controller_db(&self) -> Option<&ControllerDb> {
        self.controller_db.as_ref()
    }

    pub fn target_db(&self) -> Option<&TargetDb> {
        self.target_db.as_ref()
    }

    pub const fn audit_db(&self) -> &AuditDb {
        &self.audit_db
    }

    /// Strictly `false` in `controller`-only mode.
    pub const fn can_bind_target_listener(&self) -> bool {
        self.mode.has_target()
    }

    /// Strictly `false` in `controller`-only mode.
    pub const fn can_emit_discovery(&self) -> bool {
        self.mode.has_target()
    }

    /// Strictly `false` in `target`-only mode.
    pub const fn can_run_voice_or_intent(&self) -> bool {
        self.mode.has_controller()
    }
}

/// Sensitive Target/Node Admin mutations gated by [`FreshLocalAuth`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdminMutation {
    StartPairing,
    RevokePeer,
    SetPolicy,
    SetVisibility,
    SetKill,
    ClearKill,
    EnrollOtp,
}

#[derive(Debug, Clone)]
pub struct LocalAuthContext {
    pub mutation: AdminMutation,
    pub peer_uid: Option<u32>,
    pub peer_pid: Option<i32>,
}

/// Callback invoked by `AdminServer` before any sensitive Target Admin mutation.
pub trait FreshLocalAuth: Send + Sync {
    fn authorize(&self, ctx: &LocalAuthContext) -> Result<(), NodeError>;
}

/// Verifies the connecting Unix socket peer belongs to the same effective UID.
#[derive(Debug, Clone, Copy, Default)]
pub struct SameUidLocalAuth;

impl FreshLocalAuth for SameUidLocalAuth {
    fn authorize(&self, ctx: &LocalAuthContext) -> Result<(), NodeError> {
        let expected_uid = geteuid().as_raw();
        match ctx.peer_uid {
            Some(uid) if uid == expected_uid => Ok(()),
            Some(uid) => Err(NodeError::LocalAuthDenied(format!(
                "peer UID {uid} does not match daemon UID {expected_uid}"
            ))),
            None => Err(NodeError::LocalAuthDenied(
                "missing peer credentials on local admin socket".into(),
            )),
        }
    }
}

/// Verifies the connecting Unix socket peer belongs to the same effective UID AND passes
/// a fresh OS authentication prompt via `pkcheck` (when available).
#[derive(Debug, Clone, Copy, Default)]
pub struct PolkitLocalAuth;

impl FreshLocalAuth for PolkitLocalAuth {
    fn authorize(&self, ctx: &LocalAuthContext) -> Result<(), NodeError> {
        SameUidLocalAuth.authorize(ctx)?;
        let Some(pid) = ctx.peer_pid else {
            return Err(NodeError::LocalAuthDenied(
                "missing peer PID for fresh local OS authentication".into(),
            ));
        };
        let status = std::process::Command::new("pkcheck")
            .args([
                "--process",
                &pid.to_string(),
                "--action-id",
                "org.freedesktop.policykit.exec",
                "--allow-user-interaction",
            ])
            .status()
            .map_err(|e| {
                NodeError::LocalAuthDenied(format!(
                    "failed to invoke OS authentication (`pkcheck`) for {:?}: {e}",
                    ctx.mutation
                ))
            })?;
        if !status.success() {
            return Err(NodeError::LocalAuthDenied(format!(
                "fresh local OS authentication failed or was cancelled for {:?}",
                ctx.mutation
            )));
        }
        Ok(())
    }
}

/// Rejects every local admin mutation (useful for testing fail-closed admin gating).
#[derive(Debug, Clone, Copy, Default)]
pub struct DenyLocalAuth;

impl FreshLocalAuth for DenyLocalAuth {
    fn authorize(&self, ctx: &LocalAuthContext) -> Result<(), NodeError> {
        Err(NodeError::LocalAuthDenied(format!(
            "fresh local authentication denied for {:?}",
            ctx.mutation
        )))
    }
}

/// Closure adapter for custom [`FreshLocalAuth`] callbacks.
pub struct FnLocalAuth<F>(pub F);

impl<F> FreshLocalAuth for FnLocalAuth<F>
where
    F: Fn(&LocalAuthContext) -> Result<(), NodeError> + Send + Sync,
{
    fn authorize(&self, ctx: &LocalAuthContext) -> Result<(), NodeError> {
        (self.0)(ctx)
    }
}

#[derive(Debug, Clone)]
pub struct CommandContext {
    pub peer_uid: Option<u32>,
    pub peer_pid: Option<i32>,
    pub mode: NodeMode,
}

/// Pluggable handler for `control.sock` traffic (`ofo-controller` / `ofo-target`).
pub trait LocalCommandHandler: Send + Sync {
    fn capability_list(&self) -> BoxFuture<'_, Result<pb::CapabilityList, NodeError>>;

    fn issue_freshness_token(
        &self,
        _ctx: CommandContext,
    ) -> BoxFuture<'_, Result<[u8; 16], NodeError>> {
        Box::pin(async move {
            let mut tok = [0u8; 16];
            getrandom::getrandom(&mut tok)
                .map_err(|e| NodeError::InvalidArgument(format!("rng failed: {e}")))?;
            Ok(tok)
        })
    }

    fn handle_command(
        &self,
        ctx: CommandContext,
        cmd: pb::Command,
    ) -> BoxFuture<'_, Vec<pb::Frame>>;

    fn handle_plan(&self, ctx: CommandContext, plan: pb::Plan) -> BoxFuture<'_, Vec<pb::Frame>>;

    fn handle_cancel(
        &self,
        ctx: CommandContext,
        cancel: pb::Cancel,
    ) -> BoxFuture<'_, Vec<pb::Frame>>;

    fn handle_confirmation_reply(
        &self,
        ctx: CommandContext,
        reply: pb::ConfirmationReply,
    ) -> BoxFuture<'_, Vec<pb::Frame>>;

    fn handle_event(&self, ctx: CommandContext, event: pb::Event) -> BoxFuture<'_, Vec<pb::Frame>>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingSessionInfo {
    pub pattern: String,
    pub timeout_secs: u32,
    pub message: String,
}

/// Pluggable hook for initiating single-flight Pairing Mode (`ofo-target` / `ofo-controller`).
pub trait PairingHandler: Send + Sync {
    fn start_pairing(
        &self,
        pattern: HandshakePattern,
        timeout_secs: u32,
    ) -> BoxFuture<'_, Result<PairingSessionInfo, NodeError>>;
}

/// Runtime trait passed to `ControlServer` and `AdminServer`.
pub trait NodeRuntime: Send + Sync {
    fn node(&self) -> &OfoNode;
    fn command_handler(&self) -> &dyn LocalCommandHandler;
    fn pairing_handler(&self) -> &dyn PairingHandler;
    fn local_auth(&self) -> &dyn FreshLocalAuth;
}

/// Phase 1 default command handler validating catalog schemas and local Tier 9 Kill.
pub struct DefaultCommandHandler {
    node: Arc<OfoNode>,
}

impl DefaultCommandHandler {
    pub fn new(node: Arc<OfoNode>) -> Self {
        Self { node }
    }
}

fn error_frame(request_id: Vec<u8>, code: pb::ErrorCode, message: impl Into<String>) -> pb::Frame {
    pb::Frame {
        freshness_token: None,
        body: Some(pb::frame::Body::Error(pb::Error {
            request_id,
            code: code as i32,
            message: message.into(),
        })),
    }
}

impl LocalCommandHandler for DefaultCommandHandler {
    fn capability_list(&self) -> BoxFuture<'_, Result<pb::CapabilityList, NodeError>> {
        Box::pin(async move {
            if !self.node.mode().has_target() {
                return Ok(pb::CapabilityList {
                    capabilities: Vec::new(),
                });
            }
            Ok(build_proto_manifest(
                Platform::Linux,
                |def| def.execution_plane != ExecutionPlane::ElevatedRunner,
                |_, _| Vec::new(),
            ))
        })
    }

    fn handle_command(
        &self,
        _ctx: CommandContext,
        cmd: pb::Command,
    ) -> BoxFuture<'_, Vec<pb::Frame>> {
        Box::pin(async move {
            let req_id = cmd.meta.as_ref().map(|m| m.id.clone()).unwrap_or_default();

            let def = match validate_builtin_command(&cmd) {
                Ok(def) => def,
                Err(ofo_catalog::CatalogError::UnknownCapability(cap)) => {
                    return vec![error_frame(
                        req_id,
                        pb::ErrorCode::UnknownCapability,
                        format!("Unknown capability: {cap}"),
                    )];
                }
                Err(err) => {
                    return vec![error_frame(
                        req_id,
                        pb::ErrorCode::InvalidArgs,
                        err.to_string(),
                    )];
                }
            };

            if def.cap_id == ofo_catalog::CapabilityId::ControlKill {
                let Some(target_db) = self.node.target_db() else {
                    return vec![error_frame(
                        req_id,
                        pb::ErrorCode::Denied,
                        "This node is running in controller-only mode.",
                    )];
                };
                let now_ms = boottime_now_ms();
                if let Err(err) = target_db.set_killed(true, Some(now_ms)) {
                    return vec![error_frame(req_id, pb::ErrorCode::Denied, err.to_string())];
                }
                let digest = *blake3::hash(def.id.as_bytes()).as_bytes();
                let _ = self.node.audit_db().append(
                    *self.node.identity().node_id(),
                    def.id,
                    pb::Status::Killed as u32,
                    digest,
                    now_ms,
                );
                return vec![pb::Frame {
                    freshness_token: None,
                    body: Some(pb::frame::Body::Result(pb::Result {
                        request_id: req_id,
                        status: pb::Status::Killed as i32,
                        values: Vec::new(),
                        files: Vec::new(),
                        items: Vec::new(),
                        pending_request_ids: Vec::new(),
                    })),
                }];
            }

            if let Some(target_db) = self.node.target_db()
                && let Ok(state) = target_db.node_state()
                && state.killed
            {
                return vec![error_frame(
                    req_id,
                    pb::ErrorCode::Killed,
                    "Remote control is stopped on this device.",
                )];
            }

            if cmd.meta.as_ref().is_some_and(|m| m.dry_run) {
                return vec![pb::Frame {
                    freshness_token: None,
                    body: Some(pb::frame::Body::Result(pb::Result {
                        request_id: req_id,
                        status: pb::Status::Ok as i32,
                        values: vec![
                            pb::Arg {
                                name: "capability".into(),
                                value: Some(pb::arg::Value::StringValue(def.id.into())),
                            },
                            pb::Arg {
                                name: "tier".into(),
                                value: Some(pb::arg::Value::IntValue(i64::from(def.tier.as_u8()))),
                            },
                            pb::Arg {
                                name: "dry_run".into(),
                                value: Some(pb::arg::Value::BoolValue(true)),
                            },
                        ],
                        files: Vec::new(),
                        items: Vec::new(),
                        pending_request_ids: Vec::new(),
                    })),
                }];
            }

            vec![error_frame(
                req_id,
                pb::ErrorCode::Denied,
                "No Target execution runtime is attached in this build.",
            )]
        })
    }

    fn handle_plan(&self, _ctx: CommandContext, plan: pb::Plan) -> BoxFuture<'_, Vec<pb::Frame>> {
        Box::pin(async move {
            let req_id = plan.meta.as_ref().map(|m| m.id.clone()).unwrap_or_default();
            vec![error_frame(
                req_id,
                pb::ErrorCode::Denied,
                "No Plan execution runtime is attached in this build.",
            )]
        })
    }

    fn handle_cancel(
        &self,
        _ctx: CommandContext,
        _cancel: pb::Cancel,
    ) -> BoxFuture<'_, Vec<pb::Frame>> {
        Box::pin(async move {
            vec![pb::Frame {
                freshness_token: None,
                body: Some(pb::frame::Body::Result(pb::Result {
                    request_id: Vec::new(),
                    status: pb::Status::Cancelled as i32,
                    values: Vec::new(),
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
        Box::pin(async move {
            vec![error_frame(
                reply.challenge_id,
                pb::ErrorCode::Denied,
                "No confirmation runtime is attached in this build.",
            )]
        })
    }

    fn handle_event(
        &self,
        _ctx: CommandContext,
        _event: pb::Event,
    ) -> BoxFuture<'_, Vec<pb::Frame>> {
        Box::pin(async move {
            if !self.node.can_run_voice_or_intent() {
                return vec![error_frame(
                    Vec::new(),
                    pb::ErrorCode::Denied,
                    "This node is running in target-only mode; intent interpretation is disabled.",
                )];
            }
            vec![error_frame(
                Vec::new(),
                pb::ErrorCode::Denied,
                "No Controller intent runtime is attached in this build.",
            )]
        })
    }
}

/// Phase 1 default pairing hook until `ofo-target` / `ofo-controller` Noise pairing is attached.
#[derive(Debug, Clone, Copy, Default)]
pub struct DefaultPairingHandler;

impl PairingHandler for DefaultPairingHandler {
    fn start_pairing(
        &self,
        pattern: HandshakePattern,
        timeout_secs: u32,
    ) -> BoxFuture<'_, Result<PairingSessionInfo, NodeError>> {
        Box::pin(async move {
            let pattern_name = match pattern {
                HandshakePattern::Xx => "short_code (Noise_XX)",
                HandshakePattern::XxPsk3 => "qr (Noise_XXpsk3)",
                HandshakePattern::Ik => {
                    return Err(NodeError::InvalidArgument(
                        "pairing requires short_code (XX) or qr (XXpsk3)".into(),
                    ));
                }
            };
            Ok(PairingSessionInfo {
                pattern: pattern_name.into(),
                timeout_secs,
                message: format!(
                    "Pairing mode ({pattern_name}) armed for {timeout_secs} s; attach transport listener to complete handshake."
                ),
            })
        })
    }
}

/// Standard [`NodeRuntime`] implementation with pluggable handlers.
pub struct OfoNodeRuntime {
    node: Arc<OfoNode>,
    command_handler: Arc<dyn LocalCommandHandler>,
    pairing_handler: Arc<dyn PairingHandler>,
    local_auth: Arc<dyn FreshLocalAuth>,
}

impl OfoNodeRuntime {
    pub fn new(node: Arc<OfoNode>) -> Self {
        let command_handler = Arc::new(DefaultCommandHandler::new(Arc::clone(&node)));
        Self {
            node,
            command_handler,
            pairing_handler: Arc::new(DefaultPairingHandler),
            local_auth: Arc::new(SameUidLocalAuth),
        }
    }

    pub fn builder(node: Arc<OfoNode>) -> OfoNodeRuntimeBuilder {
        OfoNodeRuntimeBuilder::new(node)
    }

    pub fn node_arc(&self) -> &Arc<OfoNode> {
        &self.node
    }
}

impl NodeRuntime for OfoNodeRuntime {
    fn node(&self) -> &OfoNode {
        &self.node
    }

    fn command_handler(&self) -> &dyn LocalCommandHandler {
        &*self.command_handler
    }

    fn pairing_handler(&self) -> &dyn PairingHandler {
        &*self.pairing_handler
    }

    fn local_auth(&self) -> &dyn FreshLocalAuth {
        &*self.local_auth
    }
}

pub struct OfoNodeRuntimeBuilder {
    node: Arc<OfoNode>,
    command_handler: Option<Arc<dyn LocalCommandHandler>>,
    pairing_handler: Option<Arc<dyn PairingHandler>>,
    local_auth: Option<Arc<dyn FreshLocalAuth>>,
}

impl OfoNodeRuntimeBuilder {
    pub fn new(node: Arc<OfoNode>) -> Self {
        Self {
            node,
            command_handler: None,
            pairing_handler: None,
            local_auth: None,
        }
    }

    pub fn with_command_handler(mut self, handler: Arc<dyn LocalCommandHandler>) -> Self {
        self.command_handler = Some(handler);
        self
    }

    pub fn with_pairing_handler(mut self, handler: Arc<dyn PairingHandler>) -> Self {
        self.pairing_handler = Some(handler);
        self
    }

    pub fn with_local_auth(mut self, auth: Arc<dyn FreshLocalAuth>) -> Self {
        self.local_auth = Some(auth);
        self
    }

    pub fn build(self) -> OfoNodeRuntime {
        let command_handler = self
            .command_handler
            .unwrap_or_else(|| Arc::new(DefaultCommandHandler::new(Arc::clone(&self.node))));
        let pairing_handler = self
            .pairing_handler
            .unwrap_or_else(|| Arc::new(DefaultPairingHandler));
        let local_auth = self
            .local_auth
            .unwrap_or_else(|| Arc::new(SameUidLocalAuth));
        OfoNodeRuntime {
            node: self.node,
            command_handler,
            pairing_handler,
            local_auth,
        }
    }
}
