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
use crate::db::{
    AuditDb, AuditTipAnchor, ControllerDb, EnvelopeAuditTipAnchor, GrantPolicy, TargetDb,
    Visibility,
};
use crate::error::NodeError;
use crate::identity::{Keystore, NodeIdentity, NodeKeyEnvelope, ensure_secure_dir};
use crate::settings::NodeSettings;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
pub type AuditAnchorFactory = Box<dyn FnOnce(&str) -> Arc<dyn AuditTipAnchor>>;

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
    settings: std::sync::Mutex<NodeSettings>,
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
        Self::open_with_envelope(data_dir, mode, None)
    }

    /// Opens a Node for `data_dir`, wrapping `<data_dir>/node.key` with `envelope` when
    /// available and anchoring `audit.db`'s tip in `anchor` (preferring an OS-keyring-backed
    /// [`AuditTipAnchor`] outside `<data_dir>` over the file-backed [`EnvelopeAuditTipAnchor`]
    /// fallback).
    pub fn open_with_envelope(
        data_dir: impl AsRef<Path>,
        mode: NodeMode,
        envelope: Option<Arc<dyn NodeKeyEnvelope>>,
    ) -> Result<Self, NodeError> {
        let anchor = envelope.as_ref().map(|env| {
            Arc::new(EnvelopeAuditTipAnchor::new(
                data_dir.as_ref().join("audit.tip"),
                Arc::clone(env),
            )) as Arc<dyn AuditTipAnchor>
        });
        Self::open_with_envelope_and_anchor(data_dir, mode, envelope, anchor)
    }

    /// Same as [`Self::open_with_envelope`], but accepts an explicit [`AuditTipAnchor`]
    /// (for example an OS-keyring-backed anchor stored outside `<data_dir>`).
    pub fn open_with_envelope_and_anchor(
        data_dir: impl AsRef<Path>,
        mode: NodeMode,
        envelope: Option<Arc<dyn NodeKeyEnvelope>>,
        anchor: Option<Arc<dyn AuditTipAnchor>>,
    ) -> Result<Self, NodeError> {
        Self::open_with_envelope_and_anchor_for_node(
            data_dir,
            mode,
            envelope,
            anchor.map(|a| {
                Box::new(move |_display_id: &str| a)
                    as Box<dyn FnOnce(&str) -> Arc<dyn AuditTipAnchor>>
            }),
        )
    }

    /// Opens a Node and builds a node-scoped [`AuditTipAnchor`] keyed by the loaded
    /// node's `display_id`, so multiple data directories under one OS user never share
    /// or overwrite each other's audit anchor.
    pub fn open_with_envelope_and_anchor_for_node(
        data_dir: impl AsRef<Path>,
        mode: NodeMode,
        envelope: Option<Arc<dyn NodeKeyEnvelope>>,
        anchor_for_node: Option<AuditAnchorFactory>,
    ) -> Result<Self, NodeError> {
        let data_dir = data_dir.as_ref().to_path_buf();
        ensure_secure_dir(&data_dir)?;

        let keystore = Keystore::for_data_dir(&data_dir);
        let identity = keystore.load_or_generate_with_envelope(envelope.as_deref())?;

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

        let audit_key = blake3::derive_key("ofo:v1:audit_mac", identity.private_key());
        let anchor = anchor_for_node.map(|f| f(identity.display_id()));
        let audit_db = match anchor {
            Some(anchor) => {
                AuditDb::open_keyed_with_anchor(&data_dir.join("audit.db"), audit_key, anchor)?
            }
            None => AuditDb::open_keyed(&data_dir.join("audit.db"), audit_key)?,
        };
        // Never refuse to start the node if audit verification fails or keyring is locked:
        // start in restricted state so Kill/Halt, revocation, status, and review stay available.
        if let Err(err) = audit_db.verify_integrity() {
            eprintln!(
                "ofo audit warning: starting in restricted mode ({}): {err}",
                audit_db.health().as_str()
            );
        }

        let settings = std::sync::Mutex::new(NodeSettings::load(&data_dir));

        Ok(Self {
            settings,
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

    pub fn settings(&self) -> NodeSettings {
        *self.settings.lock().expect("settings mutex poisoned")
    }

    /// Applies `changes` all-or-nothing: validated, audited, saved, then live.
    pub fn update_settings(&self, changes: &[(&str, u64)]) -> Result<NodeSettings, NodeError> {
        let mut current = self.settings.lock().expect("settings mutex poisoned");
        let mut next = *current;
        for (name, value) in changes {
            next.set(name, *value)?;
        }
        let mut hasher = blake3::Hasher::new();
        for (name, value, _) in next.fields() {
            hasher.update(name.as_bytes());
            hasher.update(&value.to_be_bytes());
        }
        self.audit_db.append(
            *self.identity.node_id(),
            crate::ipc::admin_ops::SETTINGS_SET,
            pb::Status::Ok as u32,
            *hasher.finalize().as_bytes(),
            crate::clock::boottime_now_ms(),
        )?;
        next.save(&self.data_dir)?;
        *current = next;
        Ok(next)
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
    SetSettings,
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

/// Default: same-UID callers may only make the node *safer* (latch Kill, revoke a Peer).
/// Anything that loosens security needs an explicit [`FreshLocalAuth`] from the host.
#[derive(Debug, Clone, Copy, Default)]
pub struct RestrictiveLocalAuth;

impl FreshLocalAuth for RestrictiveLocalAuth {
    fn authorize(&self, ctx: &LocalAuthContext) -> Result<(), NodeError> {
        SameUidLocalAuth.authorize(ctx)?;
        match ctx.mutation {
            AdminMutation::SetKill | AdminMutation::RevokePeer | AdminMutation::SetSettings => {
                Ok(())
            }
            other => Err(NodeError::LocalAuthDenied(format!(
                "{other:?} needs fresh local authentication, and none is configured"
            ))),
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
        // Synchronous `pkcheck` is intentional: IPC callers invoke `authorize()` inside
        // `tokio::task::spawn_blocking`, and no hard timeout is set so an interactive OS
        // authentication prompt is not aborted while the user is responding.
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
    /// Cryptographically derived `source_node` (`ofo:v1:node_id` over `remote_static_pubkey`)
    /// when serving a remote Noise transport session; `None` on local same-UID `control.sock`.
    pub authenticated_source_node: Option<[u8; 32]>,
    /// Monotonic local session identifier when bound to a Noise transport connection.
    pub session_id: Option<u64>,
}

/// Pluggable handler for `control.sock` and authenticated remote Target traffic (`ofo-controller` / `ofo-target`).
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

    /// Invoked when an authenticated transport session closes so session-bound tokens can be discarded.
    fn session_closed(&self, _ctx: CommandContext) {}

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
    pub listen_addrs: Vec<String>,
    pub qr_payload: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingSasInfo {
    pub peer_display_id: String,
    pub sas_code: String,
    pub expires_at_boottime_ms: u64,
}

/// Pluggable hook for initiating single-flight Pairing Mode (`ofo-target` / `ofo-controller`).
pub trait PairingHandler: Send + Sync {
    fn start_pairing(
        &self,
        pattern: HandshakePattern,
        timeout_secs: u32,
    ) -> BoxFuture<'_, Result<PairingSessionInfo, NodeError>>;

    /// Returns `true` when Target Pairing Mode is currently armed and unexpired.
    fn is_pairing_open(&self) -> bool {
        false
    }

    /// Returns any in-flight Target `short_code` SAS challenge awaiting local Target owner confirmation.
    fn pending_sas(&self) -> Option<PendingSasInfo> {
        None
    }

    /// Delivers the local Target owner's approval/rejection of the active 6-digit SAS code.
    fn confirm_pending_sas(&self, _approved: bool) -> Result<(), NodeError> {
        Err(NodeError::InvalidArgument(
            "no active SAS pairing confirmation is pending".into(),
        ))
    }

    /// Cancels any active pairing window or pending SAS confirmation.
    fn cancel_window(&self) {}
}

/// Snapshot of active Target LAN listener & privacy-preserving mDNS advertisement state.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DiscoveryStatus {
    pub listening_port: Option<u16>,
    pub advertised_hostname: Option<String>,
}

/// Optional reactive hook notified when Target visibility changes or queried by `admin.status`.
pub trait DiscoveryObserver: Send + Sync {
    fn on_visibility_changed(&self, _visibility: Visibility) -> Result<(), NodeError> {
        Ok(())
    }

    fn discovery_status(&self) -> DiscoveryStatus {
        DiscoveryStatus::default()
    }

    fn discovered_endpoints(&self) -> Vec<String> {
        Vec::new()
    }

    fn on_discovery_key_rotated(&self, _new_key: zeroize::Zeroizing<[u8; 32]>) {}
}

/// Default no-op [`DiscoveryObserver`] when no LAN advertiser is attached.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoopDiscoveryObserver;

impl DiscoveryObserver for NoopDiscoveryObserver {}

static NOOP_DISCOVERY_OBSERVER: NoopDiscoveryObserver = NoopDiscoveryObserver;

/// One-time Tier 3 OTP enrollment result returned over `admin.otp.enroll`.
#[derive(Clone)]
pub struct OtpEnrollmentInfo {
    pub controller_display_id: String,
    pub controller_node_id_hex: String,
    pub secret_base32: String,
    pub otpauth_uri: String,
}

impl std::fmt::Debug for OtpEnrollmentInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OtpEnrollmentInfo")
            .field("controller_display_id", &self.controller_display_id)
            .field("secret_base32", &"[redacted]")
            .field("otpauth_uri", &"[redacted]")
            .finish()
    }
}

/// Runtime trait passed to `ControlServer` and `AdminServer`.
pub trait NodeRuntime: Send + Sync {
    fn node(&self) -> &OfoNode;
    fn command_handler(&self) -> &dyn LocalCommandHandler;
    fn pairing_handler(&self) -> &dyn PairingHandler;
    fn local_auth(&self) -> &dyn FreshLocalAuth;
    fn discovery_observer(&self) -> &dyn DiscoveryObserver {
        &NOOP_DISCOVERY_OBSERVER
    }

    /// Returns whether a paired Controller currently has a Tier 3 Standard OTP secret enrolled.
    /// Defaults to `false` when no secret store is attached.
    fn is_otp_enrolled(&self, _controller_node_id: &[u8; 32]) -> bool {
        false
    }

    /// Optional mDNS/BLE warm discovery cache used to resolve paired peer endpoints when
    /// `peer_endpoints` is empty or stale (e.g. after pairing as responder or DHCP renewal).
    fn warm_cache(&self) -> Option<Arc<crate::transport::WarmDiscoveryCache>> {
        None
    }

    /// Optional negative endpoint cache paired with [`Self::warm_cache`].
    fn negative_cache(&self) -> Option<Arc<crate::transport::NegativeEndpointCache>> {
        None
    }

    /// Ephemeral mDNS instance label currently advertised by this node (when discoverable).
    fn mdns_label(&self) -> Option<String> {
        None
    }

    /// Enrolls a Tier 3 Standard OTP secret for `controller_id`.
    ///
    /// Fails closed unless the host daemon attaches an OS-enveloped OTP store.
    fn enroll_otp(&self, _controller_id: &str) -> Result<OtpEnrollmentInfo, NodeError> {
        Err(NodeError::InvalidArgument(
            "OTP enrollment is not configured on this daemon.".into(),
        ))
    }

    /// Removes a revoked Controller's Tier 3 Standard OTP secret when an OTP store is attached.
    fn remove_controller_otp(&self, _controller_node_id: &[u8; 32]) -> Result<(), NodeError> {
        Ok(())
    }
}

/// Outcome of a single authenticated 1-RTT `Noise_IK` `Ping`/`Pong` reachability probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerProbeResult {
    pub display_id: String,
    pub reachable: bool,
    pub last_seen_unix_ms: u64,
}

/// Concurrently probes all non-revoked paired Peers for a Controller/Dual node using
/// short-budget 1-RTT `Noise_IK` `Ping`/`Pong` keepalives. Updates `last_seen_unix_ms` and
/// authenticated endpoints on success; never evicts cached endpoints on failure.
pub async fn probe_peers(
    runtime: &Arc<dyn NodeRuntime>,
    clock: Arc<dyn crate::clock::ClockSource>,
) -> Vec<PeerProbeResult> {
    let Some(cdb) = runtime.node().controller_db() else {
        return Vec::new();
    };
    let peers = cdb.list_peers(false).unwrap_or_default();
    if peers.is_empty() {
        return Vec::new();
    }
    let warm_cache = runtime
        .warm_cache()
        .unwrap_or_else(|| Arc::new(crate::transport::WarmDiscoveryCache::default()));
    let neg_cache = runtime
        .negative_cache()
        .unwrap_or_else(|| Arc::new(crate::transport::NegativeEndpointCache::default()));
    let mut set = tokio::task::JoinSet::new();
    for peer in peers {
        let runtime_c = Arc::clone(runtime);
        let warm_c = Arc::clone(&warm_cache);
        let neg_c = Arc::clone(&neg_cache);
        let clock_c = Arc::clone(&clock);
        set.spawn(async move {
            let node_c = runtime_c.node();
            let probe_timeout = std::time::Duration::from_millis(2_500);
            let res = tokio::time::timeout(probe_timeout, async {
                let ik = crate::transport::connect_ik_happy_eyeballs(
                    node_c,
                    &peer.node_id,
                    &warm_c,
                    &neg_c,
                    crate::transport::HappyEyeballsConfig {
                        cached_head_start_ms: 350,
                        total_budget_ms: 2_200,
                        ..crate::transport::HappyEyeballsConfig::default()
                    },
                )
                .await?;
                let (mut sess, _) = crate::ControllerSession::open_over_ik(
                    node_c,
                    ik,
                    crate::transport::cached_peer_manifest_hash(node_c, &peer.node_id),
                    crate::transport::ControllerSessionConfig::from_settings(&node_c.settings()),
                    clock_c,
                )
                .await?;
                sess.send_keepalive().await?;
                Ok::<(), crate::transport::TransportError>(())
            })
            .await;
            let reachable = matches!(res, Ok(Ok(())));
            let last_seen_unix_ms = if reachable {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
                    .unwrap_or(0);
                if let Some(cdb) = node_c.controller_db() {
                    let _ = cdb.touch_peer_last_seen(&peer.node_id, now);
                }
                if let Some(tdb) = node_c.target_db() {
                    let _ = tdb.touch_controller_last_seen(&peer.node_id, now);
                }
                now
            } else {
                node_c
                    .controller_db()
                    .and_then(|db| db.peer_last_seen_map().ok())
                    .and_then(|m| m.get(&peer.node_id).copied())
                    .unwrap_or(0)
                    .max(peer.paired_at_unix_ms)
            };
            PeerProbeResult {
                display_id: peer.display_id,
                reachable,
                last_seen_unix_ms,
            }
        });
    }
    let mut out = Vec::new();
    while let Some(joined) = set.join_next().await {
        if let Ok(item) = joined {
            out.push(item);
        }
    }
    out.sort_by(|a, b| a.display_id.cmp(&b.display_id));
    out
}

/// Default command handler validating catalog schemas and local Tier 9 Kill.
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
        ctx: CommandContext,
        cmd: pb::Command,
    ) -> BoxFuture<'_, Vec<pb::Frame>> {
        Box::pin(async move {
            let req_id = cmd.meta.as_ref().map(|m| m.id.clone()).unwrap_or_default();
            let self_id = *self.node.identity().node_id();
            let actor_id = ctx.authenticated_source_node.unwrap_or(self_id);

            if ctx.authenticated_source_node.is_some() {
                let Some(meta) = cmd.meta.as_ref() else {
                    return vec![error_frame(
                        req_id,
                        pb::ErrorCode::InvalidArgs,
                        "Command is missing request metadata.",
                    )];
                };
                if meta.target_node.as_slice() != self_id {
                    return vec![error_frame(
                        req_id,
                        pb::ErrorCode::Denied,
                        "Request target does not match this node.",
                    )];
                }
            }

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
                if ctx.authenticated_source_node.is_some() {
                    let allowed = matches!(
                        target_db.get_controller_grant(&actor_id, def.id),
                        Ok(Some(pol)) if pol != GrantPolicy::Off
                    );
                    if !allowed {
                        return vec![error_frame(
                            req_id,
                            pb::ErrorCode::Denied,
                            "Refused: remote stop is not allowed for this controller.",
                        )];
                    }
                }
                let now_ms = boottime_now_ms();
                if let Err(err) = target_db.set_killed(true, Some(now_ms)) {
                    return vec![error_frame(req_id, pb::ErrorCode::Denied, err.to_string())];
                }
                let digest = *blake3::hash(def.id.as_bytes()).as_bytes();
                // Kill stays latched even if auditing fails, but the caller is told.
                let audited = self.node.audit_db().append(
                    actor_id,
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
                        values: if audited.is_ok() {
                            Vec::new()
                        } else {
                            vec![pb::Arg {
                                name: "audit_recorded".into(),
                                value: Some(pb::arg::Value::BoolValue(false)),
                            }]
                        },
                        files: Vec::new(),
                        items: Vec::new(),
                        pending_request_ids: Vec::new(),
                    })),
                }];
            }

            // While audit is unavailable or failed, refuse all new remote AND self Commands
            // (ControlKill is handled above and continues to work). Controllers receive only a
            // short generic refusal with ERROR_CODE_DENIED — no integrity details.
            if self.node.audit_db().is_restricted() {
                return vec![error_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "Refused: this device is not accepting commands right now.",
                )];
            }

            if let Some(target_db) = self.node.target_db() {
                if let Ok(state) = target_db.node_state()
                    && state.killed
                {
                    return vec![error_frame(
                        req_id,
                        pb::ErrorCode::Killed,
                        "Remote control is stopped on this device.",
                    )];
                }
                if ctx.authenticated_source_node.is_some() {
                    let allowed = matches!(
                        target_db.get_controller_grant(&actor_id, def.id),
                        Ok(Some(pol)) if pol != GrantPolicy::Off
                    );
                    if !allowed {
                        return vec![error_frame(
                            req_id,
                            pb::ErrorCode::Denied,
                            format!("Refused: {} is not allowed for this controller.", def.id),
                        )];
                    }
                }
            }

            if cmd.meta.as_ref().is_some_and(|m| m.dry_run) {
                let digest = *blake3::hash(def.id.as_bytes()).as_bytes();
                if self
                    .node
                    .audit_db()
                    .append(
                        actor_id,
                        def.id,
                        pb::Status::Ok as u32,
                        digest,
                        boottime_now_ms(),
                    )
                    .is_err()
                {
                    return vec![error_frame(
                        req_id,
                        pb::ErrorCode::Denied,
                        "Refused: the audit log could not be written.",
                    )];
                }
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
            vec![error_frame(
                Vec::new(),
                pb::ErrorCode::Denied,
                "No execution runtime is attached; nothing was cancelled.",
            )]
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

/// Default pairing hook used when no [`PairingCoordinator`] is attached.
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
                listen_addrs: Vec::new(),
                qr_payload: None,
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
    discovery_observer: Arc<dyn DiscoveryObserver>,
}

impl OfoNodeRuntime {
    pub fn new(node: Arc<OfoNode>) -> Self {
        let command_handler = Arc::new(DefaultCommandHandler::new(Arc::clone(&node)));
        Self {
            node,
            command_handler,
            pairing_handler: Arc::new(DefaultPairingHandler),
            local_auth: Arc::new(RestrictiveLocalAuth),
            discovery_observer: Arc::new(NoopDiscoveryObserver),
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

    fn discovery_observer(&self) -> &dyn DiscoveryObserver {
        &*self.discovery_observer
    }
}

pub struct OfoNodeRuntimeBuilder {
    node: Arc<OfoNode>,
    command_handler: Option<Arc<dyn LocalCommandHandler>>,
    pairing_handler: Option<Arc<dyn PairingHandler>>,
    local_auth: Option<Arc<dyn FreshLocalAuth>>,
    discovery_observer: Option<Arc<dyn DiscoveryObserver>>,
}

impl OfoNodeRuntimeBuilder {
    pub fn new(node: Arc<OfoNode>) -> Self {
        Self {
            node,
            command_handler: None,
            pairing_handler: None,
            local_auth: None,
            discovery_observer: None,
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

    pub fn with_discovery_observer(mut self, observer: Arc<dyn DiscoveryObserver>) -> Self {
        self.discovery_observer = Some(observer);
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
            .unwrap_or_else(|| Arc::new(RestrictiveLocalAuth));
        let discovery_observer = self
            .discovery_observer
            .unwrap_or_else(|| Arc::new(NoopDiscoveryObserver));
        OfoNodeRuntime {
            node: self.node,
            command_handler,
            pairing_handler,
            local_auth,
            discovery_observer,
        }
    }
}
