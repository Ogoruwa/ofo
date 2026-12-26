//! Split local IPC servers (`control.sock` & `admin.sock`) and client over `PlainFrameCodec`.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use futures_util::{SinkExt, StreamExt};
use ofo_proto::{HandshakePattern, PROTOCOL_VERSION, PlainFrameCodec, pb};
use rustix::process::geteuid;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::watch;
use tokio_util::codec::Framed;

use crate::clock::boottime_now_ms;
use crate::db::{GrantPolicy, Visibility};
use crate::error::NodeError;
use crate::identity::ensure_secure_dir;
use crate::runtime::{AdminMutation, CommandContext, LocalAuthContext, NodeRuntime};

pub const CONTROL_SOCK_NAME: &str = "control.sock";
pub const ADMIN_SOCK_NAME: &str = "admin.sock";

pub mod admin_ops {
    pub const STATUS: &str = "admin.status";
    pub const VISIBILITY_GET: &str = "admin.visibility.get";
    pub const VISIBILITY_SET: &str = "admin.visibility.set";
    pub const KILL_SET: &str = "admin.kill.set";
    pub const PAIR_START: &str = "admin.pair.start";
    pub const PAIR_STATUS: &str = "admin.pair.status";
    pub const PAIR_CONFIRM: &str = "admin.pair.confirm";
    pub const PAIR_LIST: &str = "admin.pair.list";
    pub const PAIR_REVOKE: &str = "admin.pair.revoke";
    pub const POLICY_LIST: &str = "admin.policy.list";
    pub const POLICY_SET: &str = "admin.policy.set";
    pub const AUDIT_LIST: &str = "admin.audit.list";
    pub const AUDIT_VERIFY: &str = "admin.audit.verify";
}

struct SocketCleanupGuard {
    path: PathBuf,
}

impl Drop for SocketCleanupGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn bind_secure_unix_listener(path: &Path) -> Result<(UnixListener, SocketCleanupGuard), NodeError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        ensure_secure_dir(parent)?;
    }
    if path.exists() {
        fs::remove_file(path)?;
    }
    let listener = UnixListener::bind(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok((
        listener,
        SocketCleanupGuard {
            path: path.to_path_buf(),
        },
    ))
}

fn check_peer_same_uid(stream: &UnixStream) -> Result<(Option<u32>, Option<i32>), NodeError> {
    let cred = stream.peer_cred()?;
    let peer_uid = cred.uid();
    let expected_uid = geteuid().as_raw();
    if peer_uid != expected_uid {
        return Err(NodeError::LocalAuthDenied(format!(
            "rejected local IPC peer UID {peer_uid} (expected {expected_uid})"
        )));
    }
    Ok((Some(peer_uid), cred.pid()))
}

fn arg_str<'a>(args: &'a [pb::Arg], name: &str) -> Option<&'a str> {
    args.iter()
        .find(|a| a.name == name)
        .and_then(|a| match &a.value {
            Some(pb::arg::Value::StringValue(s)) => Some(s.as_str()),
            _ => None,
        })
}

fn arg_bool(args: &[pb::Arg], name: &str) -> Option<bool> {
    args.iter()
        .find(|a| a.name == name)
        .and_then(|a| match &a.value {
            Some(pb::arg::Value::BoolValue(b)) => Some(*b),
            _ => None,
        })
}

fn arg_int(args: &[pb::Arg], name: &str) -> Option<i64> {
    args.iter()
        .find(|a| a.name == name)
        .and_then(|a| match &a.value {
            Some(pb::arg::Value::IntValue(n)) => Some(*n),
            _ => None,
        })
}

fn str_arg(name: &str, value: impl Into<String>) -> pb::Arg {
    pb::Arg {
        name: name.into(),
        value: Some(pb::arg::Value::StringValue(value.into())),
    }
}

fn bool_arg(name: &str, value: bool) -> pb::Arg {
    pb::Arg {
        name: name.into(),
        value: Some(pb::arg::Value::BoolValue(value)),
    }
}

fn int_arg(name: &str, value: i64) -> pb::Arg {
    pb::Arg {
        name: name.into(),
        value: Some(pb::arg::Value::IntValue(value)),
    }
}

fn err_frame(request_id: Vec<u8>, code: pb::ErrorCode, message: impl Into<String>) -> pb::Frame {
    pb::Frame {
        freshness_token: None,
        body: Some(pb::frame::Body::Error(pb::Error {
            request_id,
            code: code as i32,
            message: message.into(),
        })),
    }
}

fn ok_result(request_id: Vec<u8>, values: Vec<pb::Arg>, items: Vec<pb::Choice>) -> pb::Frame {
    pb::Frame {
        freshness_token: None,
        body: Some(pb::frame::Body::Result(pb::Result {
            request_id,
            status: pb::Status::Ok as i32,
            values,
            files: Vec::new(),
            items,
            pending_request_ids: Vec::new(),
        })),
    }
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// Control IPC server (`control.sock`, `0600` permissions).
pub struct ControlServer {
    listener: UnixListener,
    _guard: SocketCleanupGuard,
    path: PathBuf,
    runtime: Arc<dyn NodeRuntime>,
}

impl ControlServer {
    pub fn bind(path: impl AsRef<Path>, runtime: Arc<dyn NodeRuntime>) -> Result<Self, NodeError> {
        let path = path.as_ref().to_path_buf();
        let (listener, guard) = bind_secure_unix_listener(&path)?;
        Ok(Self {
            listener,
            _guard: guard,
            path,
            runtime,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub async fn serve(self, mut shutdown: watch::Receiver<bool>) -> Result<(), NodeError> {
        loop {
            tokio::select! {
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
                accept_res = self.listener.accept() => {
                    let (stream, _) = accept_res?;
                    let runtime = Arc::clone(&self.runtime);
                    tokio::spawn(async move {
                        let _ = handle_control_conn(stream, runtime).await;
                    });
                }
            }
        }
        Ok(())
    }
}

async fn handle_control_conn(
    stream: UnixStream,
    runtime: Arc<dyn NodeRuntime>,
) -> Result<(), NodeError> {
    let (peer_uid, peer_pid) = check_peer_same_uid(&stream)?;
    let mut framed = Framed::new(stream, PlainFrameCodec::new());
    let ctx = CommandContext {
        peer_uid,
        peer_pid,
        mode: runtime.node().mode(),
        authenticated_source_node: None,
        session_id: None,
    };

    while let Some(frame_res) = framed.next().await {
        let frame = match frame_res {
            Ok(f) => f,
            Err(err) => {
                let _ = framed
                    .send(err_frame(
                        Vec::new(),
                        pb::ErrorCode::InvalidArgs,
                        err.to_string(),
                    ))
                    .await;
                break;
            }
        };

        let responses = dispatch_control_frame(&*runtime, ctx.clone(), frame).await;
        for resp in responses {
            framed.send(resp).await?;
        }
    }
    Ok(())
}

async fn dispatch_control_frame(
    runtime: &dyn NodeRuntime,
    ctx: CommandContext,
    frame: pb::Frame,
) -> Vec<pb::Frame> {
    match frame.body {
        Some(pb::frame::Body::Ping(_)) => vec![pb::Frame {
            freshness_token: None,
            body: Some(pb::frame::Body::Pong(pb::Pong {})),
        }],
        Some(pb::frame::Body::Hello(_)) => {
            let mode = runtime.node().mode();
            let manifest_hash = match runtime.command_handler().capability_list().await {
                Ok(list) if mode.has_target() => list.encode_with_manifest_hash().1.to_vec(),
                _ => Vec::new(),
            };
            let freshness_token = if mode.has_target() {
                runtime
                    .command_handler()
                    .issue_freshness_token(ctx)
                    .await
                    .ok()
                    .map(|t| t.to_vec())
            } else {
                None
            };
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
                Err(err) => vec![err_frame(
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
                Err(err) => vec![err_frame(
                    Vec::new(),
                    pb::ErrorCode::Denied,
                    err.to_string(),
                )],
            }
        }
        Some(pb::frame::Body::Command(cmd)) => {
            if cmd.capability.starts_with("admin.") {
                let req_id = cmd.meta.as_ref().map(|m| m.id.clone()).unwrap_or_default();
                return vec![err_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "Admin operations are only accepted on admin.sock.",
                )];
            }
            runtime.command_handler().handle_command(ctx, cmd).await
        }
        Some(pb::frame::Body::Plan(plan)) => runtime.command_handler().handle_plan(ctx, plan).await,
        Some(pb::frame::Body::Cancel(cancel)) => {
            runtime.command_handler().handle_cancel(ctx, cancel).await
        }
        Some(pb::frame::Body::ConfirmationReply(reply)) => {
            runtime
                .command_handler()
                .handle_confirmation_reply(ctx, reply)
                .await
        }
        Some(pb::frame::Body::Event(event)) => {
            runtime.command_handler().handle_event(ctx, event).await
        }
        _ => vec![err_frame(
            Vec::new(),
            pb::ErrorCode::InvalidArgs,
            "Unsupported frame on control.sock.",
        )],
    }
}

/// Target/Node Admin IPC server (`admin.sock`, `0600` permissions, gated on [`crate::FreshLocalAuth`]).
pub struct AdminServer {
    listener: UnixListener,
    _guard: SocketCleanupGuard,
    path: PathBuf,
    runtime: Arc<dyn NodeRuntime>,
}

impl AdminServer {
    pub fn bind(path: impl AsRef<Path>, runtime: Arc<dyn NodeRuntime>) -> Result<Self, NodeError> {
        let path = path.as_ref().to_path_buf();
        let (listener, guard) = bind_secure_unix_listener(&path)?;
        Ok(Self {
            listener,
            _guard: guard,
            path,
            runtime,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub async fn serve(self, mut shutdown: watch::Receiver<bool>) -> Result<(), NodeError> {
        loop {
            tokio::select! {
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
                accept_res = self.listener.accept() => {
                    let (stream, _) = accept_res?;
                    let runtime = Arc::clone(&self.runtime);
                    tokio::spawn(async move {
                        let _ = handle_admin_conn(stream, runtime).await;
                    });
                }
            }
        }
        Ok(())
    }
}

async fn handle_admin_conn(
    stream: UnixStream,
    runtime: Arc<dyn NodeRuntime>,
) -> Result<(), NodeError> {
    let (peer_uid, peer_pid) = check_peer_same_uid(&stream)?;
    let mut framed = Framed::new(stream, PlainFrameCodec::new());

    while let Some(frame_res) = framed.next().await {
        let frame = match frame_res {
            Ok(f) => f,
            Err(err) => {
                let _ = framed
                    .send(err_frame(
                        Vec::new(),
                        pb::ErrorCode::InvalidArgs,
                        err.to_string(),
                    ))
                    .await;
                break;
            }
        };

        let resp = dispatch_admin_frame(&*runtime, peer_uid, peer_pid, frame).await;
        framed.send(resp).await?;
    }
    Ok(())
}

#[allow(clippy::result_large_err)]
fn require_auth(
    runtime: &dyn NodeRuntime,
    mutation: AdminMutation,
    peer_uid: Option<u32>,
    peer_pid: Option<i32>,
    req_id: &[u8],
) -> Result<(), pb::Frame> {
    let ctx = LocalAuthContext {
        mutation,
        peer_uid,
        peer_pid,
    };
    runtime.local_auth().authorize(&ctx).map_err(|err| {
        err_frame(
            req_id.to_vec(),
            pb::ErrorCode::Denied,
            format!("Refused: {err}"),
        )
    })
}

async fn dispatch_admin_frame(
    runtime: &dyn NodeRuntime,
    peer_uid: Option<u32>,
    peer_pid: Option<i32>,
    frame: pb::Frame,
) -> pb::Frame {
    match frame.body {
        Some(pb::frame::Body::Ping(_)) => pb::Frame {
            freshness_token: None,
            body: Some(pb::frame::Body::Pong(pb::Pong {})),
        },
        Some(pb::frame::Body::Hello(_)) => {
            let mode = runtime.node().mode();
            pb::Frame {
                freshness_token: None,
                body: Some(pb::frame::Body::Hello(pb::Hello {
                    protocol_version: u32::from(PROTOCOL_VERSION),
                    manifest_hash: Vec::new(),
                    controller: mode.has_controller(),
                    target: mode.has_target(),
                })),
            }
        }
        Some(pb::frame::Body::Command(cmd)) => {
            let req_id = cmd.meta.as_ref().map(|m| m.id.clone()).unwrap_or_default();
            if !cmd.capability.starts_with("admin.") {
                return err_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "Only admin operations are accepted on admin.sock.",
                );
            }
            handle_admin_command(runtime, peer_uid, peer_pid, req_id, &cmd).await
        }
        _ => err_frame(
            Vec::new(),
            pb::ErrorCode::InvalidArgs,
            "Unsupported frame on admin.sock.",
        ),
    }
}

async fn handle_admin_command(
    runtime: &dyn NodeRuntime,
    peer_uid: Option<u32>,
    peer_pid: Option<i32>,
    req_id: Vec<u8>,
    cmd: &pb::Command,
) -> pb::Frame {
    let node = runtime.node();
    match cmd.capability.as_str() {
        admin_ops::STATUS => {
            let mut values = vec![
                str_arg("display_id", node.identity().display_id()),
                str_arg("mode", node.mode().as_str()),
            ];
            if let Some(tdb) = node.target_db()
                && let Ok(state) = tdb.node_state()
            {
                values.push(str_arg("visibility", state.visibility.as_str()));
                values.push(bool_arg("killed", state.killed));
            }
            if let Some(cdb) = node.controller_db()
                && let Ok(peers) = cdb.list_peers(false)
            {
                values.push(int_arg("peer_count", peers.len() as i64));
            }
            let disc = runtime.discovery_observer().discovery_status();
            if let Some(port) = disc.listening_port {
                values.push(int_arg("listening_port", i64::from(port)));
            }
            if let Some(host) = disc.advertised_hostname {
                values.push(str_arg("advertised_hostname", host));
            }
            ok_result(req_id, values, Vec::new())
        }

        admin_ops::VISIBILITY_GET => {
            let Some(tdb) = node.target_db() else {
                return err_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "This node is running in controller-only mode.",
                );
            };
            match tdb.node_state() {
                Ok(state) => ok_result(
                    req_id,
                    vec![str_arg("visibility", state.visibility.as_str())],
                    Vec::new(),
                ),
                Err(err) => err_frame(req_id, pb::ErrorCode::Denied, err.to_string()),
            }
        }

        admin_ops::VISIBILITY_SET => {
            if let Err(err_f) = require_auth(
                runtime,
                AdminMutation::SetVisibility,
                peer_uid,
                peer_pid,
                &req_id,
            ) {
                return err_f;
            }
            let Some(tdb) = node.target_db() else {
                return err_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "This node is running in controller-only mode.",
                );
            };
            let Some(raw) = arg_str(&cmd.args, "visibility") else {
                return err_frame(
                    req_id,
                    pb::ErrorCode::InvalidArgs,
                    "Missing required string argument `visibility`.",
                );
            };
            let vis = match Visibility::parse(raw) {
                Ok(v) => v,
                Err(err) => return err_frame(req_id, pb::ErrorCode::InvalidArgs, err.to_string()),
            };
            if let Err(err) = tdb.set_visibility(vis) {
                return err_frame(req_id, pb::ErrorCode::Denied, err.to_string());
            }
            if let Err(err) = runtime.discovery_observer().on_visibility_changed(vis) {
                return err_frame(req_id, pb::ErrorCode::Denied, err.to_string());
            }
            let digest = *blake3::hash(vis.as_str().as_bytes()).as_bytes();
            let _ = node.audit_db().append(
                *node.identity().node_id(),
                admin_ops::VISIBILITY_SET,
                pb::Status::Ok as u32,
                digest,
                boottime_now_ms(),
            );
            ok_result(
                req_id,
                vec![str_arg("visibility", vis.as_str())],
                Vec::new(),
            )
        }

        admin_ops::KILL_SET => {
            let Some(killed) = arg_bool(&cmd.args, "killed") else {
                return err_frame(
                    req_id,
                    pb::ErrorCode::InvalidArgs,
                    "Missing required bool argument `killed`.",
                );
            };
            let mutation = if killed {
                AdminMutation::SetKill
            } else {
                AdminMutation::ClearKill
            };
            if let Err(err_f) = require_auth(runtime, mutation, peer_uid, peer_pid, &req_id) {
                return err_f;
            }
            let Some(tdb) = node.target_db() else {
                return err_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "This node is running in controller-only mode.",
                );
            };
            let now_ms = boottime_now_ms();
            if let Err(err) = tdb.set_killed(killed, killed.then_some(now_ms)) {
                return err_frame(req_id, pb::ErrorCode::Denied, err.to_string());
            }
            let status = if killed {
                pb::Status::Killed as u32
            } else {
                pb::Status::Ok as u32
            };
            let digest = *blake3::hash(if killed { b"kill" } else { b"clear" }).as_bytes();
            let _ = node.audit_db().append(
                *node.identity().node_id(),
                admin_ops::KILL_SET,
                status,
                digest,
                now_ms,
            );
            ok_result(req_id, vec![bool_arg("killed", killed)], Vec::new())
        }

        admin_ops::PAIR_START => {
            if let Err(err_f) = require_auth(
                runtime,
                AdminMutation::StartPairing,
                peer_uid,
                peer_pid,
                &req_id,
            ) {
                return err_f;
            }
            let pattern_str = arg_str(&cmd.args, "pattern")
                .or_else(|| arg_str(&cmd.args, "mode"))
                .unwrap_or("short_code");
            let pattern = match pattern_str {
                "short_code" | "short-code" => HandshakePattern::Xx,
                "qr" => HandshakePattern::XxPsk3,
                other => {
                    return err_frame(
                        req_id,
                        pb::ErrorCode::InvalidArgs,
                        format!("Unknown pairing pattern `{other}` (expected short-code or qr)."),
                    );
                }
            };
            let timeout_secs = arg_int(&cmd.args, "timeout_secs")
                .and_then(|v| u32::try_from(v).ok())
                .unwrap_or(90);

            match runtime
                .pairing_handler()
                .start_pairing(pattern, timeout_secs)
                .await
            {
                Ok(info) => {
                    let mut values = vec![
                        str_arg("pattern", info.pattern),
                        int_arg("timeout_secs", i64::from(info.timeout_secs)),
                        str_arg("message", info.message),
                    ];
                    if !info.listen_addrs.is_empty() {
                        values.push(str_arg("listen_addrs", info.listen_addrs.join(",")));
                    }
                    if let Some(qr) = info.qr_payload {
                        values.push(str_arg("qr_payload", qr));
                    }
                    ok_result(req_id, values, Vec::new())
                }
                Err(err) => err_frame(req_id, pb::ErrorCode::Denied, err.to_string()),
            }
        }

        admin_ops::PAIR_STATUS => {
            let mut values = Vec::new();
            if let Some(pending) = runtime.pairing_handler().pending_sas() {
                values.push(bool_arg("pending_sas", true));
                values.push(str_arg("peer_display_id", pending.peer_display_id));
                values.push(str_arg("sas_code", pending.sas_code));
            } else {
                values.push(bool_arg("pending_sas", false));
            }
            ok_result(req_id, values, Vec::new())
        }

        admin_ops::PAIR_CONFIRM => {
            if let Err(err_f) = require_auth(
                runtime,
                AdminMutation::StartPairing,
                peer_uid,
                peer_pid,
                &req_id,
            ) {
                return err_f;
            }
            let Some(approved) = arg_bool(&cmd.args, "approved") else {
                return err_frame(
                    req_id,
                    pb::ErrorCode::InvalidArgs,
                    "Missing required bool argument `approved`.",
                );
            };
            match runtime.pairing_handler().confirm_pending_sas(approved) {
                Ok(()) => ok_result(req_id, vec![bool_arg("approved", approved)], Vec::new()),
                Err(err) => err_frame(req_id, pb::ErrorCode::InvalidArgs, err.to_string()),
            }
        }

        admin_ops::PAIR_LIST => {
            let mut by_id: HashMap<String, String> = HashMap::new();
            if let Some(cdb) = node.controller_db()
                && let Ok(peers) = cdb.list_peers(false)
            {
                for p in peers {
                    let label = if p.name.is_empty() {
                        format!("peer {}", &p.display_id[..8.min(p.display_id.len())])
                    } else {
                        p.name
                    };
                    by_id.insert(p.display_id, label);
                }
            }
            if let Some(tdb) = node.target_db()
                && let Ok(ctrls) = tdb.list_paired_controllers(false)
            {
                for c in ctrls {
                    let label = if c.name.is_empty() {
                        format!("controller {}", &c.display_id[..8.min(c.display_id.len())])
                    } else {
                        c.name
                    };
                    by_id.entry(c.display_id).or_insert(label);
                }
            }
            let mut items: Vec<pb::Choice> = by_id
                .into_iter()
                .map(|(id, label)| pb::Choice { id, label })
                .collect();
            items.sort_by(|a, b| a.id.cmp(&b.id));
            ok_result(req_id, Vec::new(), items)
        }

        admin_ops::PAIR_REVOKE => {
            if let Err(err_f) = require_auth(
                runtime,
                AdminMutation::RevokePeer,
                peer_uid,
                peer_pid,
                &req_id,
            ) {
                return err_f;
            }
            let Some(peer_id) =
                arg_str(&cmd.args, "node_id").or_else(|| arg_str(&cmd.args, "controller_node_id"))
            else {
                return err_frame(
                    req_id,
                    pb::ErrorCode::InvalidArgs,
                    "Missing required string argument `node_id`.",
                );
            };
            let mut revoked_any = false;
            if let Some(cdb) = node.controller_db()
                && let Ok(changed) = cdb.revoke_peer_by_display_id(peer_id)
            {
                revoked_any |= changed;
            }
            if let Some(tdb) = node.target_db()
                && let Ok(changed) = tdb.revoke_controller_by_display_id(peer_id)
            {
                revoked_any |= changed;
            }
            if !revoked_any {
                return err_frame(
                    req_id,
                    pb::ErrorCode::InvalidArgs,
                    format!("No active paired peer matches `{peer_id}`."),
                );
            }
            let digest = *blake3::hash(peer_id.as_bytes()).as_bytes();
            let _ = node.audit_db().append(
                *node.identity().node_id(),
                admin_ops::PAIR_REVOKE,
                pb::Status::Ok as u32,
                digest,
                boottime_now_ms(),
            );
            ok_result(req_id, vec![str_arg("revoked", peer_id)], Vec::new())
        }

        admin_ops::POLICY_LIST => {
            let Some(tdb) = node.target_db() else {
                return err_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "This node is running in controller-only mode.",
                );
            };
            let filter_id = match arg_str(&cmd.args, "controller") {
                Some(ident) => match tdb.resolve_controller_id_by_display_or_name(ident) {
                    Ok(Some(cid)) => Some(cid),
                    Ok(None) => {
                        return err_frame(
                            req_id,
                            pb::ErrorCode::InvalidArgs,
                            format!("Unknown paired controller `{ident}`."),
                        );
                    }
                    Err(err) => return err_frame(req_id, pb::ErrorCode::Denied, err.to_string()),
                },
                None => None,
            };

            let paired = tdb.list_paired_controllers(true).unwrap_or_default();
            let display_map: HashMap<[u8; 32], String> = paired
                .into_iter()
                .map(|c| (c.controller_node_id, c.display_id))
                .collect();

            match tdb.list_controller_grants(filter_id.as_ref()) {
                Ok(grants) => {
                    let items = grants
                        .into_iter()
                        .map(|g| {
                            let disp = display_map
                                .get(&g.controller_node_id)
                                .cloned()
                                .unwrap_or_else(|| "unknown".into());
                            pb::Choice {
                                id: format!("{disp}:{}", g.capability),
                                label: g.policy.as_str().to_string(),
                            }
                        })
                        .collect();
                    ok_result(req_id, Vec::new(), items)
                }
                Err(err) => err_frame(req_id, pb::ErrorCode::Denied, err.to_string()),
            }
        }

        admin_ops::POLICY_SET => {
            if let Err(err_f) = require_auth(
                runtime,
                AdminMutation::SetPolicy,
                peer_uid,
                peer_pid,
                &req_id,
            ) {
                return err_f;
            }
            let Some(tdb) = node.target_db() else {
                return err_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "This node is running in controller-only mode.",
                );
            };
            let Some(controller_ident) = arg_str(&cmd.args, "controller") else {
                return err_frame(
                    req_id,
                    pb::ErrorCode::InvalidArgs,
                    "Missing required string argument `controller`.",
                );
            };
            let Some(capability) = arg_str(&cmd.args, "capability") else {
                return err_frame(
                    req_id,
                    pb::ErrorCode::InvalidArgs,
                    "Missing required string argument `capability`.",
                );
            };
            let Some(policy_raw) = arg_str(&cmd.args, "policy") else {
                return err_frame(
                    req_id,
                    pb::ErrorCode::InvalidArgs,
                    "Missing required string argument `policy`.",
                );
            };
            let policy = match GrantPolicy::parse(policy_raw) {
                Ok(p) => p,
                Err(err) => return err_frame(req_id, pb::ErrorCode::InvalidArgs, err.to_string()),
            };
            if ofo_catalog::lookup(capability).is_none() {
                return err_frame(
                    req_id,
                    pb::ErrorCode::UnknownCapability,
                    format!("Unknown capability `{capability}`."),
                );
            }
            let controller_id = match tdb.resolve_controller_id_by_display_or_name(controller_ident)
            {
                Ok(Some(cid)) => cid,
                Ok(None) => {
                    return err_frame(
                        req_id,
                        pb::ErrorCode::InvalidArgs,
                        format!("Controller `{controller_ident}` is not paired or is revoked."),
                    );
                }
                Err(err) => return err_frame(req_id, pb::ErrorCode::Denied, err.to_string()),
            };
            if let Err(err) =
                tdb.set_controller_grant(&controller_id, capability, policy, now_unix_ms())
            {
                return err_frame(req_id, pb::ErrorCode::Denied, err.to_string());
            }
            let mut hasher = blake3::Hasher::new();
            hasher.update(&controller_id);
            hasher.update(capability.as_bytes());
            hasher.update(policy.as_str().as_bytes());
            let digest = *hasher.finalize().as_bytes();
            let _ = node.audit_db().append(
                *node.identity().node_id(),
                admin_ops::POLICY_SET,
                pb::Status::Ok as u32,
                digest,
                boottime_now_ms(),
            );
            ok_result(
                req_id,
                vec![
                    str_arg("controller", controller_ident),
                    str_arg("capability", capability),
                    str_arg("policy", policy.as_str()),
                ],
                Vec::new(),
            )
        }

        admin_ops::AUDIT_VERIFY | admin_ops::AUDIT_LIST => {
            let adb = node.audit_db();
            let report = match adb.verify_integrity() {
                Ok(r) => r,
                Err(err) => return err_frame(req_id, pb::ErrorCode::Denied, err.to_string()),
            };

            let mut values = vec![
                bool_arg("verified", true),
                int_arg("anchor_seq", i64::try_from(report.anchor_seq).unwrap_or(0)),
                int_arg(
                    "entry_count",
                    i64::try_from(report.entry_count).unwrap_or(0),
                ),
            ];
            if let Some(tip) = report.tip_seq {
                values.push(int_arg("tip_seq", i64::try_from(tip).unwrap_or(0)));
            }

            if cmd.capability == admin_ops::AUDIT_VERIFY {
                return ok_result(req_id, values, Vec::new());
            }

            let limit = arg_int(&cmd.args, "limit")
                .and_then(|v| usize::try_from(v).ok())
                .unwrap_or(50);
            match adb.list_entries(limit, None) {
                Ok(entries) => {
                    let items = entries
                        .into_iter()
                        .map(|e| pb::Choice {
                            id: e.seq.to_string(),
                            label: serde_json::json!({
                                "seq": e.seq,
                                "capability": e.capability,
                                "status_code": e.status_code,
                                "recorded_at_boottime_ms": e.recorded_at_boottime_ms,
                            })
                            .to_string(),
                        })
                        .collect();
                    ok_result(req_id, values, items)
                }
                Err(err) => err_frame(req_id, pb::ErrorCode::Denied, err.to_string()),
            }
        }

        other => err_frame(
            req_id,
            pb::ErrorCode::UnknownCapability,
            format!("Unknown admin operation `{other}`."),
        ),
    }
}

/// Framed local IPC client speaking [`PlainFrameCodec`] over a Unix domain socket.
pub struct IpcClient {
    framed: Framed<UnixStream, PlainFrameCodec>,
}

impl IpcClient {
    pub async fn connect(path: impl AsRef<Path>) -> Result<Self, NodeError> {
        let stream = UnixStream::connect(path).await?;
        Ok(Self {
            framed: Framed::new(stream, PlainFrameCodec::new()),
        })
    }

    /// Sends one `pb::Frame` and awaits the single response frame.
    pub async fn request(&mut self, frame: pb::Frame) -> Result<pb::Frame, NodeError> {
        self.framed.send(frame).await.map_err(NodeError::Proto)?;
        match self.framed.next().await {
            Some(Ok(resp)) => Ok(resp),
            Some(Err(err)) => Err(NodeError::Proto(err)),
            None => Err(NodeError::Io(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "IPC server closed connection before responding",
            ))),
        }
    }

    /// Sends a frame and collects progress updates until a terminal `Result` or `Error` frame arrives.
    pub async fn request_until_terminal(
        &mut self,
        frame: pb::Frame,
    ) -> Result<Vec<pb::Frame>, NodeError> {
        self.framed.send(frame).await.map_err(NodeError::Proto)?;
        let mut out = Vec::new();
        while let Some(next) = self.framed.next().await {
            let resp = next.map_err(NodeError::Proto)?;
            let is_terminal = !matches!(resp.body, Some(pb::frame::Body::Progress(_)));
            out.push(resp);
            if is_terminal {
                break;
            }
        }
        if out.is_empty() {
            return Err(NodeError::Io(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "IPC server closed connection before responding",
            )));
        }
        Ok(out)
    }

    /// Sends `Ping` and verifies a `Pong` response.
    pub async fn ping(&mut self) -> Result<(), NodeError> {
        let resp = self
            .request(pb::Frame {
                freshness_token: None,
                body: Some(pb::frame::Body::Ping(pb::Ping {})),
            })
            .await?;
        match resp.body {
            Some(pb::frame::Body::Pong(_)) => Ok(()),
            other => Err(NodeError::Ipc(format!(
                "expected Pong response, got {other:?}"
            ))),
        }
    }
}

/// Builds a local `admin.*` `pb::Frame` command.
pub fn build_admin_frame(capability: impl Into<String>, args: Vec<pb::Arg>) -> pb::Frame {
    pb::Frame {
        freshness_token: None,
        body: Some(pb::frame::Body::Command(pb::Command {
            meta: None,
            batch_id: None,
            capability: capability.into(),
            args,
        })),
    }
}
