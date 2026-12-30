//! Split local IPC servers (`control.sock` & `admin.sock`) and client over `PlainFrameCodec`.

use std::collections::HashMap;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use futures_util::{SinkExt, StreamExt};
use ofo_proto::{HandshakePattern, PROTOCOL_VERSION, PlainFrameCodec, pb};
use rustix::fs::{FlockOperation, flock};
use rustix::process::geteuid;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::watch;
use tokio_util::codec::Framed;

use crate::clock::boottime_now_ms;
use crate::db::{GrantPolicy, Visibility};
use crate::error::NodeError;
use crate::runtime::{AdminMutation, CommandContext, LocalAuthContext, NodeRuntime};

pub const CONTROL_SOCK_NAME: &str = "control.sock";
pub const ADMIN_SOCK_NAME: &str = "admin.sock";
pub const CONTROL_SOCK_ENV: &str = "OFO_CONTROL_SOCKET";
pub const ADMIN_SOCK_ENV: &str = "OFO_ADMIN_SOCKET";

/// Maximum usable UTF-8 byte length for a Unix domain socket path (excluding the trailing NUL).
#[cfg(target_os = "macos")]
pub const MAX_UNIX_SOCKET_PATH_LEN: usize = 103;
#[cfg(not(target_os = "macos"))]
pub const MAX_UNIX_SOCKET_PATH_LEN: usize = 107;

/// Resolved local IPC endpoint paths for `ofod`, `ofo-cli`, and desktop clients.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IpcSocketPaths {
    pub control: PathBuf,
    pub admin: PathBuf,
}

/// Validates that a Unix socket path fits within the OS `sun_path` limit.
pub fn check_unix_socket_path_len(path: &Path, max_len: usize) -> Result<(), NodeError> {
    let bytes = path.as_os_str().as_encoded_bytes().len();
    if bytes > max_len {
        return Err(NodeError::Ipc(format!(
            "IPC socket path too long ({bytes} bytes > max {max_len} bytes): {}. \
             Override with {CONTROL_SOCK_ENV} / {ADMIN_SOCK_ENV}.",
            path.display()
        )));
    }
    Ok(())
}

fn non_empty_env(get_env: &mut impl FnMut(&str) -> Option<String>, key: &str) -> Option<String> {
    get_env(key)
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

fn resolve_one_socket_path(
    os: &str,
    env_key: &str,
    socket_name: &str,
    max_len: usize,
    get_env: &mut impl FnMut(&str) -> Option<String>,
) -> Result<PathBuf, NodeError> {
    if let Some(override_path) = non_empty_env(get_env, env_key) {
        if os == "windows" {
            return Err(NodeError::Ipc(
                "Windows named-pipe IPC is not yet supported.".into(),
            ));
        }
        let path = PathBuf::from(override_path);
        check_unix_socket_path_len(&path, max_len)?;
        return Ok(path);
    }

    let path = match os {
        "windows" => {
            return Err(NodeError::Ipc(
                "Windows named-pipe IPC is not yet supported.".into(),
            ));
        }
        "macos" => {
            let home = non_empty_env(get_env, "HOME").ok_or_else(|| {
                NodeError::Ipc(format!(
                    "Cannot resolve macOS IPC socket path for {socket_name}: HOME is unset. \
                     Set {env_key} or HOME."
                ))
            })?;
            PathBuf::from(home)
                .join("Library/Application Support/ofo/run")
                .join(socket_name)
        }
        _ => {
            if let Some(runtime_dir) = non_empty_env(get_env, "XDG_RUNTIME_DIR") {
                PathBuf::from(runtime_dir).join("ofo").join(socket_name)
            } else if let Some(data_home) = non_empty_env(get_env, "XDG_DATA_HOME") {
                PathBuf::from(data_home).join("ofo/run").join(socket_name)
            } else if let Some(home) = non_empty_env(get_env, "HOME") {
                PathBuf::from(home)
                    .join(".local/share/ofo/run")
                    .join(socket_name)
            } else {
                return Err(NodeError::Ipc(format!(
                    "Cannot resolve Linux IPC socket path for {socket_name}: XDG_RUNTIME_DIR, \
                     XDG_DATA_HOME, and HOME are all unset. Set {env_key}."
                )));
            }
        }
    };

    check_unix_socket_path_len(&path, max_len)?;
    Ok(path)
}

/// Resolves `control.sock` and `admin.sock` paths from an explicit OS name, max path length,
/// and environment lookup callback (shared by `ofod`, `ofo-cli`, and unit tests).
pub fn resolve_ipc_socket_paths_from_env<F>(
    os: &str,
    max_len: usize,
    mut get_env: F,
) -> Result<IpcSocketPaths, NodeError>
where
    F: FnMut(&str) -> Option<String>,
{
    let control = resolve_one_socket_path(
        os,
        CONTROL_SOCK_ENV,
        CONTROL_SOCK_NAME,
        max_len,
        &mut get_env,
    )?;
    let admin =
        resolve_one_socket_path(os, ADMIN_SOCK_ENV, ADMIN_SOCK_NAME, max_len, &mut get_env)?;
    Ok(IpcSocketPaths { control, admin })
}

/// Resolves local IPC socket paths for the current host OS and process environment.
pub fn resolve_ipc_socket_paths() -> Result<IpcSocketPaths, NodeError> {
    resolve_ipc_socket_paths_from_env(std::env::consts::OS, MAX_UNIX_SOCKET_PATH_LEN, |k| {
        std::env::var(k).ok()
    })
}

pub mod admin_ops {
    pub const STATUS: &str = "admin.status";
    pub const VISIBILITY_GET: &str = "admin.visibility.get";
    pub const VISIBILITY_SET: &str = "admin.visibility.set";
    pub const KILL_LOCAL: &str = "admin.kill.local";
    pub const KILL_REMOTE: &str = "admin.kill.remote";
    pub const AUTH_STATUS: &str = "admin.auth.status";
    pub const AUTH_UNLOCK: &str = "admin.auth.unlock";
    pub const AUTH_LOCK: &str = "admin.auth.lock";
    pub const VOICE_CONFIGURE: &str = "admin.voice.configure";
    pub const PAIR_START: &str = "admin.pair.start";
    pub const PAIR_STATUS: &str = "admin.pair.status";
    pub const PAIR_CONFIRM: &str = "admin.pair.confirm";
    pub const PAIR_CANCEL: &str = "admin.pair.cancel";
    pub const PAIR_LIST: &str = "admin.pair.list";
    pub const PAIR_PROBE: &str = "admin.pair.probe";
    pub const PAIR_REVOKE: &str = "admin.pair.revoke";
    pub const PAIR_RENAME: &str = "admin.pair.rename";
    pub const PROFILES_LIST: &str = "admin.profiles.list";
    pub const PROFILES_UPSERT: &str = "admin.profiles.upsert";
    pub const PROFILES_SELECT: &str = "admin.profiles.select";
    pub const PROFILES_DELETE: &str = "admin.profiles.delete";
    pub const TARGET_SET: &str = "admin.target.set";
    pub const DISCOVERY_LIST: &str = "admin.discovery.list";
    pub const GRANT_LIST: &str = "admin.grant.list";
    pub const GRANT_QUERY: &str = "admin.grant.query";
    pub const GRANT_SET: &str = "admin.grant.set";
    pub const CAPABILITIES_LIST: &str = "admin.capabilities.list";
    pub const OTP_ENROLL: &str = "admin.otp.enroll";
    pub const AUDIT_LIST: &str = "admin.audit.list";
    pub const AUDIT_VERIFY: &str = "admin.audit.verify";
    pub const AUDIT_EXPORT: &str = "admin.audit.export";
    pub const AUDIT_ROTATE: &str = "admin.audit.rotate";
    pub const SETTINGS_GET: &str = "admin.settings.get";
    pub const SETTINGS_SET: &str = "admin.settings.set";
}

/// Rejects symlinked IPC directories, enforces owner == current EUID, and enforces mode `0700`.
pub fn ensure_secure_ipc_dir(dir: &Path) -> Result<(), NodeError> {
    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(NodeError::Ipc(format!(
                    "refusing symlinked IPC directory: {}",
                    dir.display()
                )));
            }
            if !meta.is_dir() {
                return Err(NodeError::Ipc(format!(
                    "IPC directory path is not a directory: {}",
                    dir.display()
                )));
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
            // Ensure the leaf directory is strictly 0700 regardless of umask.
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        }
        Err(err) => return Err(NodeError::Io(err)),
    }

    let meta = fs::symlink_metadata(dir)?;
    if meta.file_type().is_symlink() {
        return Err(NodeError::Ipc(format!(
            "refusing symlinked IPC directory: {}",
            dir.display()
        )));
    }
    let expected_uid = geteuid().as_raw();
    if meta.uid() != expected_uid {
        return Err(NodeError::Ipc(format!(
            "IPC directory {} is owned by UID {} (expected {expected_uid})",
            dir.display(),
            meta.uid()
        )));
    }
    let mode = meta.permissions().mode() & 0o777;
    if mode != 0o700 {
        return Err(NodeError::UnsafePermissions {
            path: dir.display().to_string(),
            mode,
        });
    }
    Ok(())
}

/// Verifies an existing IPC socket is not a symlink, is a socket, is owned by EUID, and is `0600`.
pub fn verify_secure_ipc_socket(path: &Path) -> Result<(), NodeError> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Err(NodeError::Ipc(format!(
            "refusing symlinked IPC socket: {}",
            path.display()
        )));
    }
    if !meta.file_type().is_socket() {
        return Err(NodeError::Ipc(format!(
            "IPC path exists and is not a socket: {}",
            path.display()
        )));
    }
    let expected_uid = geteuid().as_raw();
    if meta.uid() != expected_uid {
        return Err(NodeError::Ipc(format!(
            "IPC socket {} is owned by UID {} (expected {expected_uid})",
            path.display(),
            meta.uid()
        )));
    }
    let mode = meta.permissions().mode() & 0o777;
    if mode != 0o600 {
        return Err(NodeError::UnsafePermissions {
            path: path.display().to_string(),
            mode,
        });
    }
    Ok(())
}

/// Exclusive `flock` guard held by `ofod` for the lifetime of a bound IPC socket.
#[derive(Debug)]
struct IpcDaemonLock {
    _file: File,
}

fn acquire_ipc_daemon_lock(socket_path: &Path) -> Result<IpcDaemonLock, NodeError> {
    let file_name = socket_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| {
            NodeError::Ipc(format!(
                "IPC socket path has no valid file name: {}",
                socket_path.display()
            ))
        })?;
    let parent = socket_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| {
            NodeError::Ipc(format!(
                "IPC socket path has no parent directory: {}",
                socket_path.display()
            ))
        })?;
    let lock_path = parent.join(format!("{file_name}.lock"));

    if let Ok(meta) = fs::symlink_metadata(&lock_path)
        && meta.file_type().is_symlink()
    {
        return Err(NodeError::Ipc(format!(
            "refusing symlinked IPC lock file: {}",
            lock_path.display()
        )));
    }

    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(&lock_path)?;
    fs::set_permissions(&lock_path, fs::Permissions::from_mode(0o600))?;
    flock(&file, FlockOperation::NonBlockingLockExclusive).map_err(|_| {
        NodeError::AlreadyRunning(format!(
            "another ofod instance holds IPC lock {}",
            lock_path.display()
        ))
    })?;
    Ok(IpcDaemonLock { _file: file })
}

#[derive(Debug)]
struct SocketCleanupGuard {
    path: PathBuf,
    _lock: IpcDaemonLock,
}

impl Drop for SocketCleanupGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn bind_secure_unix_listener(path: &Path) -> Result<(UnixListener, SocketCleanupGuard), NodeError> {
    check_unix_socket_path_len(path, MAX_UNIX_SOCKET_PATH_LEN)?;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        ensure_secure_ipc_dir(parent)?;
    }

    // Hold an exclusive daemon lock before inspecting or removing any stale socket so a second
    // `ofod` process can never unlink a live daemon's socket.
    let lock = acquire_ipc_daemon_lock(path)?;

    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(NodeError::Ipc(format!(
                    "refusing symlinked IPC socket: {}",
                    path.display()
                )));
            }
            if !meta.file_type().is_socket() {
                return Err(NodeError::Ipc(format!(
                    "refusing to remove non-socket file at IPC path: {}",
                    path.display()
                )));
            }
            fs::remove_file(path)?;
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(NodeError::Io(err)),
    }

    let listener = UnixListener::bind(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    verify_secure_ipc_socket(path)?;
    Ok((
        listener,
        SocketCleanupGuard {
            path: path.to_path_buf(),
            _lock: lock,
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

/// Each setting with its `_min` and `_max`, so the UI never hardcodes ranges.
fn settings_args(settings: &crate::settings::NodeSettings) -> Vec<pb::Arg> {
    let int = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
    let defaults: std::collections::HashMap<&str, u64> = crate::settings::NodeSettings::default()
        .fields()
        .into_iter()
        .map(|(name, value, _)| (name, value))
        .collect();
    settings
        .fields()
        .into_iter()
        .flat_map(|(name, value, range)| {
            let default_val = defaults.get(name).copied().unwrap_or(value);
            [
                int_arg(name, int(value)),
                int_arg(&format!("{name}_min"), int(*range.start())),
                int_arg(&format!("{name}_max"), int(*range.end())),
                int_arg(&format!("{name}_default"), int(default_val)),
            ]
        })
        .collect()
}

fn hex_lower(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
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

const AUDIT_REFUSED: &str = "Not changed: the audit log could not be written.";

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

/// Hot-swappable voice runtime slots shared between [`ControlServer`] and `admin.voice.configure`.
#[cfg(feature = "voice")]
#[derive(Clone, Default)]
pub struct ControlVoiceSlots {
    pub processor: Arc<std::sync::RwLock<Option<Arc<dyn crate::voice::VoiceStopProcessor>>>>,
    pub capture: Arc<std::sync::RwLock<Option<Arc<dyn crate::voice::VoiceCaptureHook>>>>,
    pub wake_hook: Arc<std::sync::RwLock<Option<Arc<dyn crate::voice::VoiceWakeWordHook>>>>,
}

/// Control IPC server (`control.sock`, `0600` permissions).
pub struct ControlServer {
    listener: UnixListener,
    _guard: SocketCleanupGuard,
    path: PathBuf,
    runtime: Arc<dyn NodeRuntime>,
    next_conn_id: Arc<AtomicU64>,
    #[cfg(feature = "voice")]
    voice: Option<Arc<tokio::sync::Mutex<crate::voice::VoiceController>>>,
    #[cfg(feature = "voice")]
    voice_slots: ControlVoiceSlots,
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
            next_conn_id: Arc::new(AtomicU64::new(1)),
            #[cfg(feature = "voice")]
            voice: None,
            #[cfg(feature = "voice")]
            voice_slots: ControlVoiceSlots::default(),
        })
    }

    /// Attaches a controller-role [`crate::voice::VoiceController`] to `control.sock`.
    ///
    /// Target-only Nodes ignore `voice.start`/`voice.stop`/`voice.cancel` and fail closed.
    #[cfg(feature = "voice")]
    pub fn with_voice(
        mut self,
        voice: Arc<tokio::sync::Mutex<crate::voice::VoiceController>>,
    ) -> Self {
        self.voice = Some(voice);
        self
    }

    /// Returns handles to the hot-swappable voice slots for runtime model configuration.
    #[cfg(feature = "voice")]
    pub fn voice_slots(&self) -> ControlVoiceSlots {
        self.voice_slots.clone()
    }

    /// Attaches an asynchronous [`crate::voice::VoiceStopProcessor`] so `voice.stop`
    /// runs STT off the socket-reader task without blocking `voice.cancel` or the watchdog.
    #[cfg(feature = "voice")]
    pub fn with_voice_processor(
        self,
        processor: Arc<dyn crate::voice::VoiceStopProcessor>,
    ) -> Self {
        if let Ok(mut slot) = self.voice_slots.processor.write() {
            *slot = Some(processor);
        }
        self
    }

    /// Attaches a local microphone [`crate::voice::VoiceCaptureHook`] opened on `voice.start`
    /// and closed on stop, cancel, error, timeout, or disconnect.
    #[cfg(feature = "voice")]
    pub fn with_voice_capture(self, capture: Arc<dyn crate::voice::VoiceCaptureHook>) -> Self {
        if let Ok(mut slot) = self.voice_slots.capture.write() {
            *slot = Some(capture);
        }
        self
    }

    /// Attaches a host [`crate::voice::VoiceWakeWordHook`] invoked on `voice.set_wake_word`.
    #[cfg(feature = "voice")]
    pub fn with_voice_wake_word_hook(self, hook: Arc<dyn crate::voice::VoiceWakeWordHook>) -> Self {
        if let Ok(mut slot) = self.voice_slots.wake_hook.write() {
            *slot = Some(hook);
        }
        self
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
                    let Ok((stream, _)) = accept_res else {
                        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                        continue;
                    };
                    let runtime = Arc::clone(&self.runtime);
                    // Server-assigned connection ID; never trusted from client input.
                    let conn_id = self.next_conn_id.fetch_add(1, Ordering::Relaxed);
                    #[cfg(feature = "voice")]
                    let voice = self.voice.clone();
                    #[cfg(feature = "voice")]
                    let voice_slots = self.voice_slots.clone();
                    tokio::spawn(async move {
                        let _ = handle_control_conn(
                            stream,
                            runtime,
                            conn_id,
                            #[cfg(feature = "voice")]
                            voice,
                            #[cfg(feature = "voice")]
                            voice_slots,
                        )
                        .await;
                    });
                }
            }
        }
        Ok(())
    }
}

#[cfg(feature = "voice")]
fn voice_control_event_to_frame(ev: crate::voice::VoiceControlEvent) -> pb::Frame {
    use crate::voice::VoiceControlEvent;
    use ofo_voice::VoiceLifecycleEvent;

    let (name, values) = match ev {
        VoiceControlEvent::MicActive { active } => {
            ("voice.mic_active", vec![bool_arg("active", active)])
        }
        VoiceControlEvent::Standby { paused } => {
            ("voice.standby", vec![bool_arg("paused", paused)])
        }
        VoiceControlEvent::Lifecycle(life) => match life {
            VoiceLifecycleEvent::WakeDetected => ("voice.wake_detected", Vec::new()),
            VoiceLifecycleEvent::ListeningStarted => ("voice.listening_started", Vec::new()),
            VoiceLifecycleEvent::ListeningEnded { timing } => (
                "voice.listening_ended",
                vec![
                    int_arg("vad_ms", timing.vad_ms as i64),
                    int_arg("stt_ms", timing.stt_ms as i64),
                ],
            ),
            VoiceLifecycleEvent::Parsed {
                hypothesis_count, ..
            } => (
                "voice.parsed",
                vec![int_arg("hypothesis_count", hypothesis_count as i64)],
            ),
            VoiceLifecycleEvent::Dispatched { target_tier } => (
                "voice.dispatched",
                vec![int_arg("target_tier", i64::from(target_tier.as_u8()))],
            ),
            VoiceLifecycleEvent::Completed { timing, succeeded } => (
                "voice.completed",
                vec![
                    bool_arg("succeeded", succeeded),
                    int_arg("total_ms", timing.total_ms() as i64),
                ],
            ),
        },
    };
    pb::Frame {
        freshness_token: None,
        body: Some(pb::frame::Body::Event(pb::Event {
            name: name.to_owned(),
            values,
        })),
    }
}

#[cfg(feature = "voice")]
fn voice_preview_to_frame(preview: crate::voice::HeardDispatchedPreview) -> pb::Frame {
    let mut values = vec![
        str_arg("surface_id", preview.surface_id),
        str_arg("heard_text", preview.heard_text),
        str_arg("dispatched_message", preview.dispatched_message),
        bool_arg("otp_required", preview.otp_required),
    ];
    if let Some(challenge_id) = preview.challenge_id {
        values.push(str_arg("challenge_id", challenge_id));
    }
    if let Some(tier) = preview.tier {
        values.push(int_arg("tier", i64::from(tier)));
    }
    pb::Frame {
        freshness_token: None,
        body: Some(pb::frame::Body::Event(pb::Event {
            name: "voice.preview".to_owned(),
            values,
        })),
    }
}

async fn handle_control_conn(
    stream: UnixStream,
    runtime: Arc<dyn NodeRuntime>,
    conn_id: u64,
    #[cfg(feature = "voice")] voice: Option<Arc<tokio::sync::Mutex<crate::voice::VoiceController>>>,
    #[cfg(feature = "voice")] voice_slots: ControlVoiceSlots,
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

    #[cfg(feature = "voice")]
    let mut voice_pub_rx: Option<
        tokio::sync::broadcast::Receiver<crate::voice::VoiceControlEvent>,
    > = None;
    #[cfg(feature = "voice")]
    let mut voice_preview_rx: Option<
        tokio::sync::mpsc::Receiver<crate::voice::HeardDispatchedPreview>,
    > = None;

    let result = async {
        loop {
            #[cfg(feature = "voice")]
            tokio::select! {
                next_frame = framed.next() => {
                    let Some(frame_res) = next_frame else { break; };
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

                    let is_subscribe = matches!(
                        &frame.body,
                        Some(pb::frame::Body::Command(cmd))
                            if cmd.capability == crate::voice::voice_ops::SUBSCRIBE
                    );
                    if is_subscribe
                        && let Some(vc_mutex) = &voice
                    {
                        let mut vc = vc_mutex.lock().await;
                        if voice_pub_rx.is_none() {
                            voice_pub_rx = Some(vc.subscribe_public());
                        }
                        if voice_preview_rx.is_none() {
                            voice_preview_rx = Some(vc.register_session(conn_id));
                        }
                    }

                    let is_unsubscribe = matches!(
                        &frame.body,
                        Some(pb::frame::Body::Command(cmd))
                            if cmd.capability == crate::voice::voice_ops::UNSUBSCRIBE
                    );
                    if is_unsubscribe {
                        voice_preview_rx = None;
                        if let Some(vc_mutex) = &voice {
                            vc_mutex.lock().await.unregister_session(conn_id);
                        }
                    }

                    let is_voice_confirm = match &frame.body {
                        Some(pb::frame::Body::Command(cmd))
                            if cmd.capability == crate::voice::voice_ops::CONFIRM =>
                        {
                            Some(cmd.clone())
                        }
                        _ => None,
                    };
                    if let Some(cmd) = is_voice_confirm {
                        let req_id = cmd.meta.as_ref().map(|m| m.id.clone()).unwrap_or_default();
                        let approved = arg_bool(&cmd.args, "approved").unwrap_or(false);
                        let wake_word_triggered =
                            arg_bool(&cmd.args, "wake_word_triggered").unwrap_or(false);
                        let push_to_talk = arg_bool(&cmd.args, "push_to_talk").unwrap_or(false);
                        let challenge_hex = arg_str(&cmd.args, "challenge_id").unwrap_or("").trim();
                        let frames = if !runtime.node().mode().has_controller() {
                            vec![err_frame(
                                req_id,
                                pb::ErrorCode::Denied,
                                "This node is running in target-only mode.",
                            )]
                        } else if approved && (wake_word_triggered || !push_to_talk) {
                            vec![err_frame(
                                req_id,
                                pb::ErrorCode::Denied,
                                if wake_word_triggered {
                                    "Tap or type to confirm a command started by the wake word."
                                } else {
                                    "Tap, type, or hold push-to-talk to confirm; hands-free voice confirmation is unavailable."
                                },
                            )]
                        } else {
                            let decoded = if challenge_hex.len() == 32 && challenge_hex.is_ascii() {
                                (0..16)
                                    .map(|i| u8::from_str_radix(&challenge_hex[i * 2..i * 2 + 2], 16).ok())
                                    .collect::<Option<Vec<u8>>>()
                            } else {
                                None
                            };
                            match decoded {
                                Some(challenge_id) => {
                                    let ctx = CommandContext {
                                        peer_uid,
                                        peer_pid,
                                        mode: runtime.node().mode(),
                                        authenticated_source_node: None,
                                        session_id: Some(conn_id),
                                    };
                                    let reply = pb::ConfirmationReply {
                                        challenge_id,
                                        approved,
                                        otp: None,
                                    };
                                    runtime
                                        .command_handler()
                                        .handle_confirmation_reply(ctx, reply)
                                        .await
                                }
                                _ => vec![err_frame(
                                    req_id,
                                    pb::ErrorCode::InvalidArgs,
                                    "Confirmation `challenge_id` must be 32 hex chars (16 bytes).",
                                )],
                            }
                        };
                        for out in frames {
                            if framed.send(out).await.is_err() {
                                break;
                            }
                        }
                        continue;
                    }

                    let cur_processor = voice_slots
                        .processor
                        .read()
                        .ok()
                        .and_then(|g| g.clone());
                    let cur_capture = voice_slots.capture.read().ok().and_then(|g| g.clone());
                    let cur_wake_hook = voice_slots
                        .wake_hook
                        .read()
                        .ok()
                        .and_then(|g| g.clone());
                    let responses = dispatch_control_frame(
                        &*runtime,
                        ctx.clone(),
                        conn_id,
                        #[cfg(feature = "voice")]
                        ControlVoiceCtx {
                            voice: voice.as_ref(),
                            processor: cur_processor.as_deref(),
                            capture: cur_capture.as_deref(),
                            wake_hook: cur_wake_hook.as_deref(),
                        },
                        frame,
                    )
                    .await;
                    for resp in responses {
                        framed.send(resp).await?;
                    }
                }
                ev = async {
                    match voice_pub_rx.as_mut() {
                        Some(rx) => rx.recv().await,
                        None => std::future::pending().await,
                    }
                } => {
                    if let Ok(ev) = ev {
                        framed.send(voice_control_event_to_frame(ev)).await?;
                    }
                }
                preview = async {
                    match voice_preview_rx.as_mut() {
                        Some(rx) => rx.recv().await,
                        None => std::future::pending().await,
                    }
                } => {
                    if let Some(p) = preview {
                        framed.send(voice_preview_to_frame(p)).await?;
                    }
                }
            }

            #[cfg(not(feature = "voice"))]
            {
                let Some(frame_res) = framed.next().await else {
                    break;
                };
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
                let responses =
                    dispatch_control_frame(&*runtime, ctx.clone(), conn_id, frame).await;
                for resp in responses {
                    framed.send(resp).await?;
                }
            }
        }
        Ok(())
    }
    .await;

    #[cfg(feature = "voice")]
    if let Some(cap) = voice_slots.capture.read().ok().and_then(|g| g.clone()) {
        cap.stop(conn_id);
    }
    #[cfg(feature = "voice")]
    if let Some(vc) = &voice {
        vc.lock().await.on_connection_closed(conn_id);
    }

    result
}

#[cfg(feature = "voice")]
struct ControlVoiceCtx<'a> {
    voice: Option<&'a Arc<tokio::sync::Mutex<crate::voice::VoiceController>>>,
    processor: Option<&'a dyn crate::voice::VoiceStopProcessor>,
    capture: Option<&'a dyn crate::voice::VoiceCaptureHook>,
    wake_hook: Option<&'a dyn crate::voice::VoiceWakeWordHook>,
}

async fn dispatch_control_frame(
    runtime: &dyn NodeRuntime,
    ctx: CommandContext,
    conn_id: u64,
    #[cfg(feature = "voice")] voice_ctx: ControlVoiceCtx<'_>,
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
            if cmd.capability.starts_with("voice.") {
                let req_id = cmd.meta.as_ref().map(|m| m.id.clone()).unwrap_or_default();
                #[cfg(feature = "voice")]
                {
                    return handle_voice_command(
                        voice_ctx.voice,
                        voice_ctx.processor,
                        voice_ctx.capture,
                        voice_ctx.wake_hook,
                        conn_id,
                        req_id,
                        &cmd,
                    )
                    .await;
                }
                #[cfg(not(feature = "voice"))]
                {
                    let _ = conn_id;
                    return vec![err_frame(
                        req_id,
                        pb::ErrorCode::Denied,
                        "Voice support is not enabled in this build.",
                    )];
                }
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

#[cfg(feature = "voice")]
async fn handle_voice_command(
    voice: Option<&Arc<tokio::sync::Mutex<crate::voice::VoiceController>>>,
    voice_processor: Option<&dyn crate::voice::VoiceStopProcessor>,
    voice_capture: Option<&dyn crate::voice::VoiceCaptureHook>,
    voice_wake_hook: Option<&dyn crate::voice::VoiceWakeWordHook>,
    conn_id: u64,
    req_id: Vec<u8>,
    cmd: &pb::Command,
) -> Vec<pb::Frame> {
    use crate::voice::{VoiceSessionError, voice_ops};

    let Some(vc_mutex) = voice else {
        return vec![err_frame(
            req_id,
            pb::ErrorCode::Denied,
            "Voice capture is not enabled on this node.",
        )];
    };

    let map_err = |err: VoiceSessionError| -> pb::Frame {
        let code = match err {
            VoiceSessionError::ControllerRoleRequired | VoiceSessionError::NotOwner => {
                pb::ErrorCode::Denied
            }
            VoiceSessionError::Busy => pb::ErrorCode::Busy,
            VoiceSessionError::NotActive
            | VoiceSessionError::CaptureTimedOut { .. }
            | VoiceSessionError::Cancelled
            | VoiceSessionError::Paused
            | VoiceSessionError::Pipeline(_) => pb::ErrorCode::InvalidArgs,
        };
        err_frame(req_id.clone(), code, err.to_string())
    };

    match cmd.capability.as_str() {
        voice_ops::PAUSE | voice_ops::RESUME => {
            let paused = cmd.capability == voice_ops::PAUSE;
            match vc_mutex.lock().await.set_paused(paused) {
                Ok(()) => vec![ok_result(
                    req_id,
                    vec![bool_arg("paused", paused)],
                    Vec::new(),
                )],
                Err(err) => vec![map_err(err)],
            }
        }
        voice_ops::SET_WAKE_WORD => {
            let enabled = arg_bool(&cmd.args, "enabled").unwrap_or(false);
            let wake_phrase = arg_str(&cmd.args, "wake_phrase").unwrap_or("");
            if let Some(hook) = voice_wake_hook {
                match hook.set_wake_word(enabled, wake_phrase) {
                    Ok(active) => vec![ok_result(
                        req_id,
                        vec![
                            bool_arg("enabled", active),
                            str_arg("wake_phrase", wake_phrase),
                        ],
                        Vec::new(),
                    )],
                    Err(err) => vec![err_frame(req_id, pb::ErrorCode::InvalidArgs, err)],
                }
            } else {
                vec![err_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "Wake-word listener is not configured on this node.",
                )]
            }
        }
        voice_ops::SUBSCRIBE => {
            vec![ok_result(
                req_id,
                vec![bool_arg("subscribed", true)],
                Vec::new(),
            )]
        }
        voice_ops::UNSUBSCRIBE => {
            vec![ok_result(
                req_id,
                vec![bool_arg("unsubscribed", true)],
                Vec::new(),
            )]
        }
        voice_ops::START => {
            let surface_id = arg_str(&cmd.args, "surface_id").unwrap_or("default");
            if let Err(err) = vc_mutex.lock().await.check_can_start() {
                return vec![map_err(err)];
            }
            if let Some(capture) = voice_capture
                && let Err(msg) = capture.start(conn_id, Arc::clone(vc_mutex))
            {
                return vec![err_frame(req_id, pb::ErrorCode::InvalidArgs, msg)];
            }
            let mut vc = vc_mutex.lock().await;
            match vc.start_capture(conn_id, surface_id) {
                Ok(()) => vec![ok_result(
                    req_id,
                    vec![bool_arg("mic_active", true)],
                    Vec::new(),
                )],
                Err(err) => {
                    if let Some(capture) = voice_capture {
                        capture.stop(conn_id);
                    }
                    vec![map_err(err)]
                }
            }
        }
        voice_ops::STOP => {
            if let Some(capture) = voice_capture {
                capture.stop(conn_id);
            }
            let drained = {
                let mut vc = vc_mutex.lock().await;
                vc.take_for_processing(conn_id)
            };
            match drained {
                Ok(mut drained) => {
                    if let Some(processor) = voice_processor {
                        processor.spawn_stop(drained, Arc::clone(vc_mutex));
                        vec![ok_result(
                            req_id,
                            vec![bool_arg("mic_active", false), bool_arg("processing", true)],
                            Vec::new(),
                        )]
                    } else {
                        // Wipe immediately if drained via control.sock without an attached STT runner.
                        drained.wipe();
                        vec![ok_result(
                            req_id,
                            vec![bool_arg("mic_active", false), bool_arg("processing", false)],
                            Vec::new(),
                        )]
                    }
                }
                Err(err) => vec![map_err(err)],
            }
        }
        voice_ops::CANCEL => {
            if let Some(capture) = voice_capture {
                capture.stop(conn_id);
            }
            let mut vc = vc_mutex.lock().await;
            match vc.cancel_capture(conn_id) {
                Ok(()) => vec![ok_result(
                    req_id,
                    vec![bool_arg("mic_active", false)],
                    Vec::new(),
                )],
                Err(err) => vec![map_err(err)],
            }
        }
        _ => vec![err_frame(
            req_id,
            pb::ErrorCode::InvalidArgs,
            "Unsupported voice operation on control.sock.",
        )],
    }
}

const DAEMON_LOCAL_UNLOCK_TTL_MS: u64 = 60_000;

/// Callback invoked by `admin.voice.configure` to verify & hot-load desktop voice models.
pub type VoiceConfigureCallback = Arc<dyn Fn(&Path) -> Result<String, String> + Send + Sync>;

#[derive(Default)]
struct DaemonLocalAuthWindow {
    expires_at_boottime_ms: std::sync::Mutex<Option<u64>>,
}

impl DaemonLocalAuthWindow {
    fn status(&self) -> (bool, u64) {
        let now = boottime_now_ms();
        let Ok(mut guard) = self.expires_at_boottime_ms.lock() else {
            return (false, 0);
        };
        match *guard {
            Some(exp) if exp > now => (true, exp - now),
            Some(_) => {
                *guard = None;
                (false, 0)
            }
            None => (false, 0),
        }
    }

    fn unlock(&self) -> u64 {
        let exp = boottime_now_ms().saturating_add(DAEMON_LOCAL_UNLOCK_TTL_MS);
        if let Ok(mut guard) = self.expires_at_boottime_ms.lock() {
            *guard = Some(exp);
        }
        DAEMON_LOCAL_UNLOCK_TTL_MS
    }

    fn lock(&self) {
        if let Ok(mut guard) = self.expires_at_boottime_ms.lock() {
            *guard = None;
        }
    }
}

struct PendingControllerSas {
    peer_display_id: String,
    sas_code: String,
    tx: Option<tokio::sync::oneshot::Sender<bool>>,
}

#[derive(Default)]
struct ControllerPairingState {
    active: bool,
    pending_sas: Option<PendingControllerSas>,
    last_peer_display_id: Option<String>,
    last_error: Option<String>,
    task: Option<tokio::task::JoinHandle<()>>,
}

#[derive(Clone, Default)]
struct AdminDeps {
    auth_window: Arc<DaemonLocalAuthWindow>,
    voice_configure: Option<VoiceConfigureCallback>,
    models_configured: Arc<std::sync::atomic::AtomicBool>,
    controller_pairing: Arc<std::sync::Mutex<ControllerPairingState>>,
}

/// Target/Node Admin IPC server (`admin.sock`, `0600` permissions, gated on [`crate::FreshLocalAuth`]).
pub struct AdminServer {
    listener: UnixListener,
    _guard: SocketCleanupGuard,
    path: PathBuf,
    runtime: Arc<dyn NodeRuntime>,
    deps: AdminDeps,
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
            deps: AdminDeps::default(),
        })
    }

    /// Attaches a hot-load callback for `admin.voice.configure` and sets initial `models_configured`.
    pub fn with_voice_configure(
        mut self,
        initial_configured: bool,
        callback: VoiceConfigureCallback,
    ) -> Self {
        self.deps
            .models_configured
            .store(initial_configured, Ordering::SeqCst);
        self.deps.voice_configure = Some(callback);
        self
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
                    let Ok((stream, _)) = accept_res else {
                        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                        continue;
                    };
                    let runtime = Arc::clone(&self.runtime);
                    let deps = self.deps.clone();
                    tokio::spawn(async move {
                        let _ = handle_admin_conn(stream, runtime, deps).await;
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
    deps: AdminDeps,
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

        let resp = dispatch_admin_frame(&runtime, &deps, peer_uid, peer_pid, frame).await;
        framed.send(resp).await?;
    }
    Ok(())
}

#[allow(clippy::result_large_err)]
async fn require_auth(
    runtime: &Arc<dyn NodeRuntime>,
    auth_window: &DaemonLocalAuthWindow,
    mutation: AdminMutation,
    peer_uid: Option<u32>,
    peer_pid: Option<i32>,
    req_id: &[u8],
) -> Result<(), pb::Frame> {
    if auth_window.status().0 {
        return Ok(());
    }
    let ctx = LocalAuthContext {
        mutation,
        peer_uid,
        peer_pid,
    };
    let rt = Arc::clone(runtime);
    let auth_res = tokio::task::spawn_blocking(move || rt.local_auth().authorize(&ctx))
        .await
        .unwrap_or_else(|e| Err(NodeError::LocalAuthDenied(e.to_string())));
    auth_res
        .map(|()| {
            auth_window.unlock();
        })
        .map_err(|err| {
            err_frame(
                req_id.to_vec(),
                pb::ErrorCode::NeedsUnlock,
                format!("Fresh local unlock required: {err}"),
            )
        })
}

async fn dispatch_admin_frame(
    runtime: &Arc<dyn NodeRuntime>,
    deps: &AdminDeps,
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
            let resp = handle_admin_command(runtime, deps, peer_uid, peer_pid, req_id, &cmd).await;
            if cmd.capability.starts_with("admin.pair.")
                && let Some(pb::frame::Body::Error(ref err)) = resp.body
            {
                eprintln!(
                    "ofo ipc error: {} (code {}): {}",
                    cmd.capability, err.code, err.message
                );
            }
            resp
        }
        _ => err_frame(
            Vec::new(),
            pb::ErrorCode::InvalidArgs,
            "Unsupported frame on admin.sock.",
        ),
    }
}

async fn open_paired_peer_session(
    runtime: &Arc<dyn NodeRuntime>,
    node: &crate::OfoNode,
    ident: &str,
    req_id: &[u8],
) -> Result<(crate::PeerRecord, crate::ControllerSession), Box<pb::Frame>> {
    let Some(cdb) = node.controller_db() else {
        return Err(Box::new(err_frame(
            req_id.to_vec(),
            pb::ErrorCode::Denied,
            "This node is running in target-only mode.",
        )));
    };
    let peers = cdb.list_peers(false).map_err(|err| {
        Box::new(err_frame(
            req_id.to_vec(),
            pb::ErrorCode::Denied,
            err.to_string(),
        ))
    })?;
    let Some(peer) = peers
        .into_iter()
        .find(|p| p.display_id == ident || p.name == ident)
    else {
        return Err(Box::new(err_frame(
            req_id.to_vec(),
            pb::ErrorCode::InvalidArgs,
            format!("No paired active peer matches `{ident}`."),
        )));
    };
    if let Some(warm_cache) = runtime.warm_cache() {
        let neg_cache = runtime
            .negative_cache()
            .unwrap_or_else(|| Arc::new(crate::transport::NegativeEndpointCache::default()));
        let ik = crate::transport::connect_ik_happy_eyeballs(
            node,
            &peer.node_id,
            &warm_cache,
            &neg_cache,
            crate::transport::HappyEyeballsConfig::default(),
        )
        .await
        .map_err(|err| {
            Box::new(err_frame(
                req_id.to_vec(),
                pb::ErrorCode::Denied,
                format!("Could not reach peer `{ident}`: {err}"),
            ))
        })?;
        let (sess, _) = crate::ControllerSession::open_over_ik(
            node,
            ik,
            None,
            crate::transport::ControllerSessionConfig::from_settings(&node.settings()),
            Arc::new(crate::clock::BoottimeClockSource),
        )
        .await
        .map_err(|err| {
            Box::new(err_frame(
                req_id.to_vec(),
                pb::ErrorCode::Denied,
                format!("Could not open session with peer `{ident}`: {err}"),
            ))
        })?;
        return Ok((peer, sess));
    }
    let endpoints = cdb.list_endpoints(&peer.node_id).unwrap_or_default();
    let Some(addr) = endpoints
        .into_iter()
        .find_map(|ep| ep.addr.parse::<std::net::SocketAddr>().ok())
    else {
        return Err(Box::new(err_frame(
            req_id.to_vec(),
            pb::ErrorCode::Denied,
            format!(
                "No cached endpoint for peer `{ident}` yet. Pair from this device or connect from the peer first so its listening address is learned."
            ),
        )));
    };
    let (sess, _) = crate::ControllerSession::open(node, &peer.node_id, addr, None)
        .await
        .map_err(|err| {
            Box::new(err_frame(
                req_id.to_vec(),
                pb::ErrorCode::Denied,
                format!("Could not reach peer `{ident}`: {err}"),
            ))
        })?;
    Ok((peer, sess))
}

async fn handle_admin_command(
    runtime: &Arc<dyn NodeRuntime>,
    deps: &AdminDeps,
    peer_uid: Option<u32>,
    peer_pid: Option<i32>,
    req_id: Vec<u8>,
    cmd: &pb::Command,
) -> pb::Frame {
    let node = runtime.node();
    match cmd.capability.as_str() {
        admin_ops::AUTH_STATUS => {
            let (unlocked, remaining_ms) = deps.auth_window.status();
            ok_result(
                req_id,
                vec![
                    bool_arg("unlocked", unlocked),
                    int_arg("remaining_ms", i64::try_from(remaining_ms).unwrap_or(0)),
                ],
                Vec::new(),
            )
        }

        admin_ops::AUTH_UNLOCK => {
            let ctx = LocalAuthContext {
                mutation: AdminMutation::SetPolicy,
                peer_uid,
                peer_pid,
            };
            let rt = Arc::clone(runtime);
            let auth_res = tokio::task::spawn_blocking(move || rt.local_auth().authorize(&ctx))
                .await
                .unwrap_or_else(|e| Err(NodeError::LocalAuthDenied(e.to_string())));
            if let Err(err) = auth_res {
                return err_frame(req_id, pb::ErrorCode::Denied, format!("Refused: {err}"));
            }
            let remaining_ms = deps.auth_window.unlock();
            ok_result(
                req_id,
                vec![
                    bool_arg("unlocked", true),
                    int_arg("remaining_ms", i64::try_from(remaining_ms).unwrap_or(0)),
                ],
                Vec::new(),
            )
        }

        admin_ops::AUTH_LOCK => {
            deps.auth_window.lock();
            ok_result(
                req_id,
                vec![bool_arg("unlocked", false), int_arg("remaining_ms", 0)],
                Vec::new(),
            )
        }

        admin_ops::VOICE_CONFIGURE => {
            if let Err(err_f) = require_auth(
                runtime,
                &deps.auth_window,
                AdminMutation::SetSettings,
                peer_uid,
                peer_pid,
                &req_id,
            )
            .await
            {
                return err_f;
            }
            let Some(models_root) = arg_str(&cmd.args, "models_root")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return err_frame(
                    req_id,
                    pb::ErrorCode::InvalidArgs,
                    "Missing required `models_root` path.",
                );
            };
            let Some(cb) = &deps.voice_configure else {
                return err_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "Voice STT hot-loading is not enabled in this daemon build.",
                );
            };
            let cb = Arc::clone(cb);
            let models_root_path = PathBuf::from(models_root);
            let result = tokio::task::spawn_blocking(move || cb(&models_root_path))
                .await
                .unwrap_or_else(|e| Err(format!("Voice model loader task failed: {e}")));
            match result {
                Ok(msg) => {
                    deps.models_configured.store(true, Ordering::SeqCst);
                    ok_result(req_id, vec![str_arg("message", msg)], Vec::new())
                }
                Err(err) => err_frame(req_id, pb::ErrorCode::InvalidArgs, err),
            }
        }

        admin_ops::SETTINGS_GET => ok_result(req_id, settings_args(&node.settings()), Vec::new()),

        admin_ops::SETTINGS_SET => {
            if let Err(err_f) = require_auth(
                runtime,
                &deps.auth_window,
                AdminMutation::SetSettings,
                peer_uid,
                peer_pid,
                &req_id,
            )
            .await
            {
                return err_f;
            }
            let mut changes = Vec::new();
            for arg in &cmd.args {
                let value = arg_int(&cmd.args, &arg.name).and_then(|v| u64::try_from(v).ok());
                let Some(value) = value else {
                    return err_frame(
                        req_id,
                        pb::ErrorCode::InvalidArgs,
                        format!("`{}` must be a whole number.", arg.name),
                    );
                };
                changes.push((arg.name.as_str(), value));
            }
            match node.update_settings(&changes) {
                Ok(next) => ok_result(req_id, settings_args(&next), Vec::new()),
                Err(err) => err_frame(req_id, pb::ErrorCode::InvalidArgs, err.to_string()),
            }
        }

        admin_ops::STATUS => {
            let (unlocked, remaining_ms) = deps.auth_window.status();
            let id = node.identity();
            let mut values = vec![
                str_arg("display_id", id.display_id()),
                str_arg("node_id_hex", hex_lower(id.node_id())),
                str_arg(
                    "short_node_id",
                    crate::display::short_node_id(id.display_id()),
                ),
                str_arg(
                    "node_id_phrase",
                    crate::display::node_id_phrase(id.node_id()),
                ),
                str_arg("version", env!("CARGO_PKG_VERSION")),
                str_arg("platform", std::env::consts::OS),
                str_arg("mode", node.mode().as_str()),
                bool_arg("local_unlocked", unlocked),
                int_arg(
                    "local_unlock_remaining_ms",
                    i64::try_from(remaining_ms).unwrap_or(0),
                ),
                bool_arg(
                    "models_configured",
                    deps.models_configured.load(Ordering::SeqCst),
                ),
            ];
            if let Some(tdb) = node.target_db()
                && let Ok(state) = tdb.node_state()
            {
                values.push(str_arg("visibility", state.visibility.as_str()));
                values.push(bool_arg("killed", state.killed));
            }
            if let Some(label) = runtime.mdns_label() {
                values.push(str_arg("mdns_label", &label));
            }
            if let Some(cdb) = node.controller_db()
                && let Ok(peers) = cdb.list_peers(false)
            {
                values.push(int_arg("peer_count", peers.len() as i64));
                if let Ok(Some(active_id)) = cdb.active_target()
                    && let Some(active_peer) = peers.iter().find(|p| p.node_id == active_id)
                {
                    values.push(str_arg("active_target_node_id", &active_peer.display_id));
                }
            }
            let disc = runtime.discovery_observer().discovery_status();
            if let Some(port) = disc.listening_port {
                values.push(int_arg("listening_port", i64::from(port)));
            }
            if let Some(host) = disc.advertised_hostname {
                values.push(str_arg("advertised_hostname", host));
            }
            let audit_health = node.audit_db().health();
            values.push(str_arg("audit_health", audit_health.as_str()));
            values.push(bool_arg(
                "rollback_protection_available",
                node.audit_db().rollback_protection_available(),
            ));
            if let Some(msg) = audit_health.reason() {
                values.push(str_arg("audit_health_message", msg));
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
                &deps.auth_window,
                AdminMutation::SetVisibility,
                peer_uid,
                peer_pid,
                &req_id,
            )
            .await
            {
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
            let digest = *blake3::hash(vis.as_str().as_bytes()).as_bytes();
            let audit = || {
                node.audit_db().append(
                    *node.identity().node_id(),
                    admin_ops::VISIBILITY_SET,
                    pb::Status::Ok as u32,
                    digest,
                    boottime_now_ms(),
                )
            };
            let tightening = matches!(vis, Visibility::Hidden);
            if !tightening && audit().is_err() {
                return err_frame(req_id, pb::ErrorCode::Denied, AUDIT_REFUSED);
            }
            if let Err(err) = tdb.set_visibility(vis) {
                return err_frame(req_id, pb::ErrorCode::Denied, err.to_string());
            }
            if let Err(err) = runtime.discovery_observer().on_visibility_changed(vis) {
                return err_frame(req_id, pb::ErrorCode::Denied, err.to_string());
            }
            let mut values = vec![str_arg("visibility", vis.as_str())];
            if tightening && audit().is_err() {
                values.push(bool_arg("audit_recorded", false));
            }
            ok_result(req_id, values, Vec::new())
        }

        admin_ops::KILL_REMOTE => {
            if let Err(err_f) = require_auth(
                runtime,
                &deps.auth_window,
                AdminMutation::SetKill,
                peer_uid,
                peer_pid,
                &req_id,
            )
            .await
            {
                return err_f;
            }
            let Some(ident) = arg_str(&cmd.args, "target_node_id")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return err_frame(
                    req_id,
                    pb::ErrorCode::InvalidArgs,
                    "Missing `target_node_id`.",
                );
            };
            let (peer, mut sess) =
                match open_paired_peer_session(runtime, node, ident, &req_id).await {
                    Ok(v) => v,
                    Err(err_f) => return *err_f,
                };
            let mut kill_req_id = [0u8; 16];
            let _ = getrandom::getrandom(&mut kill_req_id);
            let kill_cmd = pb::Command {
                meta: Some(pb::RequestMeta {
                    id: kill_req_id.to_vec(),
                    protocol_version: u32::from(ofo_proto::PROTOCOL_VERSION),
                    target_node: peer.node_id.to_vec(),
                    freshness_token: Vec::new(),
                    user_id: String::new(),
                    auth_method: pb::AuthMethod::DeviceUnlock as i32,
                    origin: pb::Origin::Text as i32,
                    issued_at_unix_ms: now_unix_ms(),
                    dry_run: false,
                }),
                capability: "control.kill".into(),
                args: Vec::new(),
                batch_id: None,
            };
            match sess.send_command(kill_cmd).await {
                Ok(pb::Frame {
                    body: Some(pb::frame::Body::Result(r)),
                    ..
                }) => {
                    let _ = node.audit_db().append(
                        *node.identity().node_id(),
                        "admin.kill.remote",
                        r.status as u32,
                        *blake3::hash(&peer.node_id).as_bytes(),
                        crate::clock::boottime_now_ms(),
                    );
                    let msg = "Remote control stopped.";
                    let mut values = r.values;
                    values.push(str_arg("message", msg));
                    ok_result(req_id, values, r.items)
                }
                Ok(pb::Frame {
                    body: Some(pb::frame::Body::Error(e)),
                    ..
                }) => err_frame(req_id, pb::ErrorCode::Denied, e.message),
                Ok(_) => err_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "Unexpected reply from peer for control.kill.",
                ),
                Err(err) => err_frame(req_id, pb::ErrorCode::Denied, err.to_string()),
            }
        }

        admin_ops::KILL_LOCAL => {
            let Some(killed) = arg_bool(&cmd.args, "killed") else {
                return err_frame(
                    req_id,
                    pb::ErrorCode::InvalidArgs,
                    "Missing required bool argument `killed`.",
                );
            };
            if !killed || node.settings().require_auth_for_local_halt != 0 {
                let mutation = if killed {
                    AdminMutation::SetKill
                } else {
                    AdminMutation::ClearKill
                };
                if let Err(err_f) = require_auth(
                    runtime,
                    &deps.auth_window,
                    mutation,
                    peer_uid,
                    peer_pid,
                    &req_id,
                )
                .await
                {
                    return err_f;
                }
            }
            let Some(tdb) = node.target_db() else {
                return err_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "This node is running in controller-only mode.",
                );
            };
            let now_ms = boottime_now_ms();
            let status = if killed {
                pb::Status::Killed as u32
            } else {
                pb::Status::Ok as u32
            };
            let digest = *blake3::hash(if killed { b"kill" } else { b"clear" }).as_bytes();
            let audit = || {
                node.audit_db().append(
                    *node.identity().node_id(),
                    admin_ops::KILL_LOCAL,
                    status,
                    digest,
                    now_ms,
                )
            };
            if !killed && audit().is_err() {
                return err_frame(req_id, pb::ErrorCode::Denied, AUDIT_REFUSED);
            }
            if let Err(err) = tdb.set_killed(killed, killed.then_some(now_ms)) {
                return err_frame(req_id, pb::ErrorCode::Denied, err.to_string());
            }
            let mut values = vec![bool_arg("killed", killed)];
            if killed && audit().is_err() {
                values.push(bool_arg("audit_recorded", false));
            }
            ok_result(req_id, values, Vec::new())
        }

        admin_ops::PAIR_START => {
            if node.audit_db().is_restricted() {
                return err_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "Pairing is blocked while the audit log is unavailable or failed.",
                );
            }
            if let Err(err_f) = require_auth(
                runtime,
                &deps.auth_window,
                AdminMutation::StartPairing,
                peer_uid,
                peer_pid,
                &req_id,
            )
            .await
            {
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
            let addr_arg = arg_str(&cmd.args, "addr").unwrap_or("").trim();
            let qr_arg = arg_str(&cmd.args, "qr_payload").unwrap_or("").trim();
            let peer_name = arg_str(&cmd.args, "peer_name")
                .unwrap_or("")
                .trim()
                .to_owned();

            // Controller initiator path when `addr` or `qr_payload` is supplied.
            if !addr_arg.is_empty() || !qr_arg.is_empty() {
                if node.controller_db().is_none() {
                    return err_frame(
                        req_id,
                        pb::ErrorCode::Denied,
                        "This node is running in target-only mode and cannot initiate pairing.",
                    );
                }
                let ctrl_state = Arc::clone(&deps.controller_pairing);
                let rt_task = Arc::clone(runtime);
                match pattern {
                    HandshakePattern::Xx => {
                        let parsed_addr: std::net::SocketAddr = match addr_arg.parse() {
                            Ok(a) => a,
                            Err(_) => {
                                return err_frame(
                                    req_id,
                                    pb::ErrorCode::InvalidArgs,
                                    "Pairing address must be IP:PORT.",
                                );
                            }
                        };
                        {
                            let mut g = ctrl_state.lock().expect("controller pairing mutex");
                            if let Some(t) = g.task.take() {
                                t.abort();
                            }
                            g.active = true;
                            g.pending_sas = None;
                            g.last_error = None;
                        }
                        let state_task = Arc::clone(&ctrl_state);
                        let task = tokio::spawn(async move {
                            let state_for_sas = Arc::clone(&state_task);
                            let res = crate::transport::pairing::pair_with_short_code(
                                rt_task.node(),
                                parsed_addr,
                                &peer_name,
                                move |peer, code| {
                                    let state_for_sas = Arc::clone(&state_for_sas);
                                    async move {
                                        let (tx, rx) = tokio::sync::oneshot::channel();
                                        if let Ok(mut g) = state_for_sas.lock() {
                                            g.pending_sas = Some(PendingControllerSas {
                                                peer_display_id: peer,
                                                sas_code: code,
                                                tx: Some(tx),
                                            });
                                        }
                                        matches!(rx.await, Ok(true))
                                    }
                                },
                            )
                            .await;
                            if let Ok(mut g) = state_task.lock() {
                                g.active = false;
                                g.pending_sas = None;
                                g.task = None;
                                match res {
                                    Ok(outcome) => {
                                        g.last_peer_display_id = Some(outcome.peer_display_id);
                                        g.last_error = None;
                                    }
                                    Err(err) => {
                                        g.last_error = Some(err.to_string());
                                    }
                                }
                            }
                        });
                        ctrl_state.lock().expect("controller pairing mutex").task = Some(task);
                    }
                    HandshakePattern::XxPsk3 => {
                        let qr = match crate::transport::pairing::QrPairingPayload::decode_compact(
                            qr_arg,
                        ) {
                            Ok(q) => q,
                            Err(err) => {
                                return err_frame(
                                    req_id,
                                    pb::ErrorCode::InvalidArgs,
                                    format!("Invalid QR pairing payload: {err}"),
                                );
                            }
                        };
                        let override_addr = if addr_arg.is_empty() {
                            None
                        } else {
                            match addr_arg.parse::<std::net::SocketAddr>() {
                                Ok(a) => Some(a),
                                Err(_) => {
                                    return err_frame(
                                        req_id,
                                        pb::ErrorCode::InvalidArgs,
                                        "Pairing address must be IP:PORT.",
                                    );
                                }
                            }
                        };
                        {
                            let mut g = ctrl_state.lock().expect("controller pairing mutex");
                            if let Some(t) = g.task.take() {
                                t.abort();
                            }
                            g.active = true;
                            g.pending_sas = None;
                            g.last_error = None;
                        }
                        let state_task = Arc::clone(&ctrl_state);
                        let task = tokio::spawn(async move {
                            let res = crate::transport::pairing::pair_with_qr(
                                rt_task.node(),
                                &qr,
                                override_addr,
                                &peer_name,
                            )
                            .await;
                            if let Ok(mut g) = state_task.lock() {
                                g.active = false;
                                g.pending_sas = None;
                                g.task = None;
                                match res {
                                    Ok(outcome) => {
                                        g.last_peer_display_id = Some(outcome.peer_display_id);
                                        g.last_error = None;
                                    }
                                    Err(err) => {
                                        g.last_error = Some(err.to_string());
                                    }
                                }
                            }
                        });
                        ctrl_state.lock().expect("controller pairing mutex").task = Some(task);
                    }
                    HandshakePattern::Ik => {
                        return err_frame(
                            req_id,
                            pb::ErrorCode::InvalidArgs,
                            "IK pattern is not valid for pairing initiation.",
                        );
                    }
                }
                let pat_label = match pattern {
                    HandshakePattern::Xx => "short_code",
                    HandshakePattern::XxPsk3 => "qr",
                    HandshakePattern::Ik => "ik",
                };
                return ok_result(
                    req_id,
                    vec![
                        str_arg("role", "controller"),
                        str_arg("pattern", pat_label),
                        int_arg("timeout_secs", i64::from(timeout_secs)),
                        str_arg(
                            "message",
                            format!(
                                "Pairing mode ({pat_label}) started for {timeout_secs} seconds."
                            ),
                        ),
                    ],
                    Vec::new(),
                );
            }

            match runtime
                .pairing_handler()
                .start_pairing(pattern, timeout_secs)
                .await
            {
                Ok(info) => {
                    let mut values = vec![
                        str_arg("role", "target"),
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

        admin_ops::PAIR_CANCEL => {
            if let Ok(mut g) = deps.controller_pairing.lock() {
                if let Some(t) = g.task.take() {
                    t.abort();
                }
                g.active = false;
                g.pending_sas = None;
                g.last_error = None;
            }
            runtime.pairing_handler().cancel_window();
            ok_result(
                req_id,
                vec![
                    bool_arg("active", false),
                    bool_arg("pending_sas", false),
                    str_arg("message", "Pairing cancelled."),
                ],
                Vec::new(),
            )
        }

        admin_ops::PAIR_STATUS => {
            let mut values = Vec::new();
            let ctrl_snapshot = deps.controller_pairing.lock().ok().map(|g| {
                (
                    g.active,
                    g.pending_sas
                        .as_ref()
                        .map(|p| (p.peer_display_id.clone(), p.sas_code.clone())),
                    g.last_peer_display_id.clone(),
                    g.last_error.clone(),
                )
            });
            if let Some((ctrl_active, ctrl_pending, ctrl_last_peer, ctrl_err)) = ctrl_snapshot
                && (ctrl_active || ctrl_pending.is_some() || ctrl_err.is_some())
            {
                values.push(bool_arg("active", ctrl_active || ctrl_pending.is_some()));
                if let Some((peer_id, sas_code)) = ctrl_pending {
                    values.push(bool_arg("pending_sas", true));
                    values.push(str_arg("peer_display_id", peer_id));
                    values.push(str_arg("sas_code", sas_code));
                } else {
                    values.push(bool_arg("pending_sas", false));
                }
                values.push(int_arg("remaining_ms", 0));
                if let Some(last_peer) = ctrl_last_peer {
                    values.push(str_arg("last_peer_display_id", last_peer));
                }
                if let Some(err) = ctrl_err {
                    values.push(str_arg("last_error", err));
                }
                return ok_result(req_id, values, Vec::new());
            }
            let pending = runtime.pairing_handler().pending_sas();
            let is_open = runtime.pairing_handler().is_pairing_open();
            let active = is_open || pending.is_some();
            values.push(bool_arg("active", active));
            if let Some(pending) = pending {
                let remaining_ms = pending
                    .expires_at_boottime_ms
                    .saturating_sub(boottime_now_ms());
                values.push(bool_arg("pending_sas", true));
                values.push(str_arg("peer_display_id", pending.peer_display_id));
                values.push(str_arg("sas_code", pending.sas_code));
                values.push(int_arg(
                    "remaining_ms",
                    i64::try_from(remaining_ms).unwrap_or(0),
                ));
            } else {
                values.push(bool_arg("pending_sas", false));
                values.push(int_arg("remaining_ms", 0));
            }
            let last_ctrl_peer = deps
                .controller_pairing
                .lock()
                .ok()
                .and_then(|g| g.last_peer_display_id.clone());
            if let Some(last_peer) = last_ctrl_peer {
                values.push(str_arg("last_peer_display_id", last_peer));
            } else if let Some(tdb) = node.target_db()
                && let Ok(peers) = tdb.list_paired_controllers(false)
                && let Some(latest) = peers.into_iter().max_by_key(|p| p.paired_at_unix_ms)
            {
                values.push(str_arg("last_peer_display_id", latest.display_id));
            }
            ok_result(req_id, values, Vec::new())
        }

        admin_ops::PAIR_CONFIRM => {
            if node.audit_db().is_restricted() {
                return err_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "Pairing is blocked while the audit log is unavailable or failed.",
                );
            }
            if let Err(err_f) = require_auth(
                runtime,
                &deps.auth_window,
                AdminMutation::StartPairing,
                peer_uid,
                peer_pid,
                &req_id,
            )
            .await
            {
                return err_f;
            }
            let Some(approved) = arg_bool(&cmd.args, "approved") else {
                return err_frame(
                    req_id,
                    pb::ErrorCode::InvalidArgs,
                    "Missing required bool argument `approved`.",
                );
            };
            let ctrl_tx = deps
                .controller_pairing
                .lock()
                .ok()
                .and_then(|mut g| g.pending_sas.as_mut().and_then(|p| p.tx.take()));
            if let Some(tx) = ctrl_tx {
                let _ = tx.send(approved);
                return ok_result(req_id, vec![bool_arg("approved", approved)], Vec::new());
            }
            match runtime.pairing_handler().confirm_pending_sas(approved) {
                Ok(()) => ok_result(req_id, vec![bool_arg("approved", approved)], Vec::new()),
                Err(err) => err_frame(req_id, pb::ErrorCode::InvalidArgs, err.to_string()),
            }
        }

        admin_ops::PAIR_LIST => {
            struct PeerEntry {
                node_id_hex: String,
                phrase: String,
                label: String,
                revoked: bool,
                role: &'static str,
                platform: String,
                version: String,
                controller_version: String,
                target_version: String,
                otp_enrolled: bool,
                last_seen_unix_ms: u64,
            }
            let mut by_id: HashMap<String, PeerEntry> = HashMap::new();
            let last_seen_map = node
                .controller_db()
                .and_then(|cdb| cdb.peer_last_seen_map().ok())
                .unwrap_or_default();
            if let Some(cdb) = node.controller_db()
                && let Ok(peers) = cdb.list_peers(false)
            {
                for p in peers {
                    let phrase = crate::display::node_id_phrase(&p.node_id);
                    let label = if p.name.trim().is_empty() {
                        phrase.clone()
                    } else {
                        p.name
                    };
                    let last_seen = last_seen_map.get(&p.node_id).copied().unwrap_or(0);
                    by_id.insert(
                        p.display_id,
                        PeerEntry {
                            node_id_hex: hex_lower(&p.node_id),
                            phrase,
                            label,
                            revoked: p.revoked,
                            role: "target",
                            platform: p.platform,
                            version: p.version.clone(),
                            controller_version: String::new(),
                            target_version: p.version,
                            otp_enrolled: false,
                            last_seen_unix_ms: last_seen,
                        },
                    );
                }
            }
            let ctrl_last_seen_map = node
                .target_db()
                .and_then(|tdb| tdb.controller_last_seen_map().ok())
                .unwrap_or_default();
            if let Some(tdb) = node.target_db()
                && let Ok(ctrls) = tdb.list_paired_controllers(false)
            {
                for c in ctrls {
                    let phrase = crate::display::node_id_phrase(&c.controller_node_id);
                    let label = if c.name.trim().is_empty() {
                        phrase.clone()
                    } else {
                        c.name
                    };
                    let otp_enrolled = runtime.is_otp_enrolled(&c.controller_node_id);
                    let ctrl_last_seen = ctrl_last_seen_map
                        .get(&c.controller_node_id)
                        .copied()
                        .unwrap_or(0);
                    by_id
                        .entry(c.display_id)
                        .and_modify(|e| {
                            e.role = "dual";
                            e.revoked = e.revoked && c.revoked;
                            e.otp_enrolled = otp_enrolled;
                            e.last_seen_unix_ms = e.last_seen_unix_ms.max(ctrl_last_seen);
                            if e.platform.is_empty() {
                                e.platform = c.platform.clone();
                            }
                            e.controller_version = c.version.clone();
                            if e.version.is_empty() {
                                e.version = c.version.clone();
                            }
                        })
                        .or_insert(PeerEntry {
                            node_id_hex: hex_lower(&c.controller_node_id),
                            phrase,
                            label,
                            revoked: c.revoked,
                            role: "controller",
                            platform: c.platform,
                            version: c.version.clone(),
                            controller_version: c.version,
                            target_version: String::new(),
                            otp_enrolled,
                            last_seen_unix_ms: ctrl_last_seen,
                        });
                }
            }
            let mut items: Vec<pb::Choice> = by_id
                .into_iter()
                .map(|(id, e)| pb::Choice {
                    id,
                    label: serde_json::json!({
                        "node_id_hex": e.node_id_hex,
                        "phrase": e.phrase,
                        "label": e.label,
                        "revoked": e.revoked,
                        "role": e.role,
                        "platform": e.platform,
                        "version": e.version,
                        "controller_version": e.controller_version,
                        "target_version": e.target_version,
                        "otp_enrolled": e.otp_enrolled,
                        "last_seen_unix_ms": e.last_seen_unix_ms,
                    })
                    .to_string(),
                })
                .collect();
            items.sort_by(|a, b| a.id.cmp(&b.id));
            ok_result(req_id, Vec::new(), items)
        }

        admin_ops::PAIR_PROBE => {
            let Some(cdb) = node.controller_db() else {
                // Target-only nodes never initiate outbound Controller probes.
                return ok_result(req_id, Vec::new(), Vec::new());
            };
            let peers = cdb.list_peers(false).unwrap_or_default();
            if peers.is_empty() {
                return ok_result(req_id, Vec::new(), Vec::new());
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
                            None,
                            crate::transport::ControllerSessionConfig::from_settings(
                                &node_c.settings(),
                            ),
                            Arc::new(crate::clock::BoottimeClockSource),
                        )
                        .await?;
                        sess.send_keepalive().await?;
                        Ok::<(), crate::transport::TransportError>(())
                    })
                    .await;
                    let reachable = matches!(res, Ok(Ok(())));
                    let last_seen_unix_ms = if reachable {
                        let now = now_unix_ms();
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
                    (peer.display_id, reachable, last_seen_unix_ms)
                });
            }
            let mut items = Vec::new();
            while let Some(joined) = set.join_next().await {
                if let Ok((id, reachable, last_seen_unix_ms)) = joined {
                    items.push(pb::Choice {
                        id,
                        label: serde_json::json!({
                            "reachable": reachable,
                            "last_seen_unix_ms": last_seen_unix_ms,
                        })
                        .to_string(),
                    });
                }
            }
            items.sort_by(|a, b| a.id.cmp(&b.id));
            ok_result(req_id, Vec::new(), items)
        }

        admin_ops::PAIR_REVOKE => {
            if let Err(err_f) = require_auth(
                runtime,
                &deps.auth_window,
                AdminMutation::RevokePeer,
                peer_uid,
                peer_pid,
                &req_id,
            )
            .await
            {
                return err_f;
            }
            let Some(peer_id) = arg_str(&cmd.args, "peer_id") else {
                return err_frame(
                    req_id,
                    pb::ErrorCode::InvalidArgs,
                    "Missing required string argument `peer_id`.",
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
            let mut values = vec![str_arg("revoked", peer_id)];
            if node
                .audit_db()
                .append(
                    *node.identity().node_id(),
                    admin_ops::PAIR_REVOKE,
                    pb::Status::Ok as u32,
                    digest,
                    boottime_now_ms(),
                )
                .is_err()
            {
                values.push(bool_arg("audit_recorded", false));
            }
            ok_result(req_id, values, Vec::new())
        }

        admin_ops::PAIR_RENAME => {
            if let Err(err_f) = require_auth(
                runtime,
                &deps.auth_window,
                AdminMutation::SetSettings,
                peer_uid,
                peer_pid,
                &req_id,
            )
            .await
            {
                return err_f;
            }
            let Some(peer_id) = arg_str(&cmd.args, "peer_id") else {
                return err_frame(
                    req_id,
                    pb::ErrorCode::InvalidArgs,
                    "Missing required string argument `peer_id`.",
                );
            };
            let Some(raw_name) = arg_str(&cmd.args, "name") else {
                return err_frame(
                    req_id,
                    pb::ErrorCode::InvalidArgs,
                    "Missing required string argument `name`.",
                );
            };
            let name = raw_name.trim();
            if name.is_empty() {
                return err_frame(
                    req_id,
                    pb::ErrorCode::InvalidArgs,
                    "Peer name cannot be empty.",
                );
            }
            let mut renamed_any = false;
            if let Some(cdb) = node.controller_db()
                && let Ok(changed) = cdb.rename_peer_by_display_id(peer_id, name)
            {
                renamed_any |= changed;
            }
            if let Some(tdb) = node.target_db()
                && let Ok(changed) = tdb.rename_controller_by_display_id(peer_id, name)
            {
                renamed_any |= changed;
            }
            if !renamed_any {
                return err_frame(
                    req_id,
                    pb::ErrorCode::InvalidArgs,
                    format!("No active paired peer matches `{peer_id}`."),
                );
            }
            let digest = *blake3::hash(format!("{peer_id}:{name}").as_bytes()).as_bytes();
            let mut values = vec![str_arg("peer_id", peer_id), str_arg("name", name)];
            if node
                .audit_db()
                .append(
                    *node.identity().node_id(),
                    admin_ops::PAIR_RENAME,
                    pb::Status::Ok as u32,
                    digest,
                    boottime_now_ms(),
                )
                .is_err()
            {
                values.push(bool_arg("audit_recorded", false));
            }
            ok_result(req_id, values, Vec::new())
        }

        admin_ops::CAPABILITIES_LIST => {
            let items = ofo_catalog::BUILTIN_CAPABILITIES
                .iter()
                .map(|cap| {
                    let tier_label = match cap.tier {
                        ofo_catalog::Tier::Read => "Read",
                        ofo_catalog::Tier::Reversible => "Reversible",
                        ofo_catalog::Tier::Disruptive => "Disruptive",
                        ofo_catalog::Tier::Destructive => "Destructive",
                        ofo_catalog::Tier::Privileged => "Privileged",
                        ofo_catalog::Tier::Kill => "Kill",
                    };
                    let meta = serde_json::json!({
                        "summary": cap.summary,
                        "consequence": cap.consequence,
                        "tier": cap.tier.as_u8(),
                        "tier_label": tier_label,
                        "minimum_grant": crate::GrantPolicy::minimum_for_tier(cap.tier).as_str(),
                        "utterance_templates": cap.utterance_templates,
                    });
                    pb::Choice {
                        id: cap.id.to_owned(),
                        label: meta.to_string(),
                    }
                })
                .collect();
            ok_result(req_id, Vec::new(), items)
        }

        admin_ops::GRANT_QUERY => {
            let Some(ident) = arg_str(&cmd.args, "node_id")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return err_frame(req_id, pb::ErrorCode::InvalidArgs, "Missing peer node_id.");
            };
            let (_, mut sess) = match open_paired_peer_session(runtime, node, ident, &req_id).await
            {
                Ok(v) => v,
                Err(err_f) => return *err_f,
            };
            let grants = match sess.query_grants().await {
                Ok(g) => g,
                Err(err) => {
                    return err_frame(
                        req_id,
                        pb::ErrorCode::Denied,
                        format!("Could not query policies from peer: {err}"),
                    );
                }
            };
            let self_display = node.identity().display_id();
            let items = grants
                .into_iter()
                .map(|g| pb::Choice {
                    id: format!("{self_display}:{}", g.capability),
                    label: serde_json::json!({
                        "grant": g.grant,
                        "label": "",
                    })
                    .to_string(),
                })
                .collect();
            ok_result(req_id, Vec::new(), items)
        }

        admin_ops::GRANT_LIST => {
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
                                label: serde_json::json!({
                                    "grant": g.policy.as_str(),
                                    "label": g.label,
                                    "controller_node_id_hex": hex_lower(&g.controller_node_id),
                                })
                                .to_string(),
                            }
                        })
                        .collect();
                    ok_result(req_id, Vec::new(), items)
                }
                Err(err) => err_frame(req_id, pb::ErrorCode::Denied, err.to_string()),
            }
        }

        admin_ops::GRANT_SET => {
            if node.audit_db().is_restricted() {
                return err_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "Grant changes are blocked while the audit log is unavailable or failed.",
                );
            }
            if let Err(err_f) = require_auth(
                runtime,
                &deps.auth_window,
                AdminMutation::SetPolicy,
                peer_uid,
                peer_pid,
                &req_id,
            )
            .await
            {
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
            let Some(policy_raw) = arg_str(&cmd.args, "grant") else {
                return err_frame(
                    req_id,
                    pb::ErrorCode::InvalidArgs,
                    "Missing required string argument `grant`.",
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
            let mut hasher = blake3::Hasher::new();
            hasher.update(&controller_id);
            hasher.update(capability.as_bytes());
            hasher.update(policy.as_str().as_bytes());
            let digest = *hasher.finalize().as_bytes();
            let audit = || {
                node.audit_db().append(
                    *node.identity().node_id(),
                    admin_ops::GRANT_SET,
                    pb::Status::Ok as u32,
                    digest,
                    boottime_now_ms(),
                )
            };
            let tightening = matches!(policy, GrantPolicy::Off);
            if !tightening && audit().is_err() {
                return err_frame(req_id, pb::ErrorCode::Denied, AUDIT_REFUSED);
            }
            let raw_label = arg_str(&cmd.args, "label").unwrap_or("").trim();
            let default_label;
            let grant_label = if raw_label.is_empty() {
                default_label = crate::display::node_id_phrase(&controller_id);
                default_label.as_str()
            } else {
                raw_label
            };
            if let Err(err) = tdb.set_controller_grant_with_label(
                &controller_id,
                capability,
                policy,
                now_unix_ms(),
                grant_label,
            ) {
                return err_frame(req_id, pb::ErrorCode::Denied, err.to_string());
            }
            if tightening && audit().is_err() {
                return err_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "Permission turned off, but the audit log could not be written.",
                );
            }
            ok_result(
                req_id,
                vec![
                    str_arg("controller", controller_ident),
                    str_arg("controller_node_id_hex", hex_lower(&controller_id)),
                    str_arg("capability", capability),
                    str_arg("grant", policy.as_str()),
                ],
                Vec::new(),
            )
        }

        admin_ops::PROFILES_LIST => {
            let Some(cdb) = node.controller_db() else {
                return err_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "Profiles are only available on controller or dual nodes.",
                );
            };
            match cdb.list_profiles() {
                Ok(profiles) => {
                    let items = profiles
                        .into_iter()
                        .map(|p| pb::Choice {
                            id: p.id.clone(),
                            label: serde_json::json!({
                                "id": p.id,
                                "name": p.name,
                                "role": p.role,
                                "created_at_unix_ms": p.created_at_unix_ms,
                                "active": p.active,
                            })
                            .to_string(),
                        })
                        .collect();
                    ok_result(req_id, Vec::new(), items)
                }
                Err(err) => err_frame(req_id, pb::ErrorCode::Denied, err.to_string()),
            }
        }

        admin_ops::PROFILES_UPSERT => {
            let Some(cdb) = node.controller_db() else {
                return err_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "Profiles are only available on controller or dual nodes.",
                );
            };
            let Some(id) = arg_str(&cmd.args, "id")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return err_frame(req_id, pb::ErrorCode::InvalidArgs, "Missing `id`.");
            };
            let Some(name) = arg_str(&cmd.args, "name")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return err_frame(req_id, pb::ErrorCode::InvalidArgs, "Missing `name`.");
            };
            let role = arg_str(&cmd.args, "role").unwrap_or("member").trim();
            if !matches!(role, "owner" | "member" | "guest") {
                return err_frame(
                    req_id,
                    pb::ErrorCode::InvalidArgs,
                    format!("Unknown profile role `{role}`."),
                );
            }
            let record = crate::db::ProfileRecord {
                id: id.to_owned(),
                name: name.to_owned(),
                role: role.to_owned(),
                created_at_unix_ms: now_unix_ms(),
                active: false,
            };
            if let Err(err) = cdb.upsert_profile(&record) {
                return err_frame(req_id, pb::ErrorCode::Denied, err.to_string());
            }
            let saved = cdb
                .list_profiles()
                .ok()
                .and_then(|list| list.into_iter().find(|p| p.id == id))
                .unwrap_or(record);
            ok_result(
                req_id,
                vec![
                    str_arg("id", saved.id),
                    str_arg("name", saved.name),
                    str_arg("role", saved.role),
                    int_arg(
                        "created_at_unix_ms",
                        i64::try_from(saved.created_at_unix_ms).unwrap_or(0),
                    ),
                    bool_arg("active", saved.active),
                ],
                Vec::new(),
            )
        }

        admin_ops::PROFILES_SELECT => {
            let Some(cdb) = node.controller_db() else {
                return err_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "Profiles are only available on controller or dual nodes.",
                );
            };
            let Some(id) = arg_str(&cmd.args, "id")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return err_frame(req_id, pb::ErrorCode::InvalidArgs, "Missing `id`.");
            };
            match cdb.select_profile(id) {
                Ok(true) => {
                    let selected = cdb
                        .list_profiles()
                        .ok()
                        .and_then(|list| list.into_iter().find(|p| p.id == id));
                    if let Some(p) = selected {
                        ok_result(
                            req_id,
                            vec![
                                str_arg("id", p.id),
                                str_arg("name", p.name),
                                str_arg("role", p.role),
                                int_arg(
                                    "created_at_unix_ms",
                                    i64::try_from(p.created_at_unix_ms).unwrap_or(0),
                                ),
                                bool_arg("active", p.active),
                            ],
                            Vec::new(),
                        )
                    } else {
                        err_frame(req_id, pb::ErrorCode::InvalidArgs, "Profile not found.")
                    }
                }
                Ok(false) => err_frame(req_id, pb::ErrorCode::InvalidArgs, "Profile not found."),
                Err(err) => err_frame(req_id, pb::ErrorCode::Denied, err.to_string()),
            }
        }

        admin_ops::PROFILES_DELETE => {
            let Some(cdb) = node.controller_db() else {
                return err_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "Profiles are only available on controller or dual nodes.",
                );
            };
            let Some(id) = arg_str(&cmd.args, "id")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return err_frame(req_id, pb::ErrorCode::InvalidArgs, "Missing `id`.");
            };
            if let Err(err) = cdb.delete_profile(id) {
                return err_frame(req_id, pb::ErrorCode::Denied, err.to_string());
            }
            match cdb.list_profiles() {
                Ok(profiles) => {
                    let items = profiles
                        .into_iter()
                        .map(|p| pb::Choice {
                            id: p.id.clone(),
                            label: serde_json::json!({
                                "id": p.id,
                                "name": p.name,
                                "role": p.role,
                                "created_at_unix_ms": p.created_at_unix_ms,
                                "active": p.active,
                            })
                            .to_string(),
                        })
                        .collect();
                    ok_result(req_id, Vec::new(), items)
                }
                Err(err) => err_frame(req_id, pb::ErrorCode::Denied, err.to_string()),
            }
        }

        admin_ops::TARGET_SET => {
            let Some(cdb) = node.controller_db() else {
                return err_frame(
                    req_id,
                    pb::ErrorCode::Denied,
                    "Active target selection requires controller or dual node mode.",
                );
            };
            let raw = arg_str(&cmd.args, "node_id").unwrap_or("").trim();
            let target_id = if raw.is_empty() {
                None
            } else {
                let peers = match cdb.list_peers(false) {
                    Ok(p) => p,
                    Err(err) => return err_frame(req_id, pb::ErrorCode::Denied, err.to_string()),
                };
                match peers.into_iter().find(|p| {
                    let hex_id: String = p.node_id.iter().map(|b| format!("{b:02x}")).collect();
                    p.display_id == raw || hex_id == raw
                }) {
                    Some(peer) => Some(peer.node_id),
                    None => {
                        return err_frame(
                            req_id,
                            pb::ErrorCode::InvalidArgs,
                            format!("Unknown target `{raw}`."),
                        );
                    }
                }
            };
            if let Err(err) = cdb.set_active_target(target_id.as_ref()) {
                return err_frame(req_id, pb::ErrorCode::Denied, err.to_string());
            }
            ok_result(
                req_id,
                vec![str_arg("active_target_node_id", raw)],
                Vec::new(),
            )
        }

        admin_ops::OTP_ENROLL => {
            if let Err(err_f) = require_auth(
                runtime,
                &deps.auth_window,
                AdminMutation::EnrollOtp,
                peer_uid,
                peer_pid,
                &req_id,
            )
            .await
            {
                return err_f;
            }
            let Some(controller_id) = arg_str(&cmd.args, "controller_node_id")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return err_frame(
                    req_id,
                    pb::ErrorCode::InvalidArgs,
                    "Missing `controller_node_id`.",
                );
            };
            match runtime.enroll_otp(controller_id) {
                Ok(info) => ok_result(
                    req_id,
                    vec![
                        str_arg("controller_display_id", info.controller_display_id),
                        str_arg("controller_node_id_hex", info.controller_node_id_hex),
                        str_arg("secret_base32", info.secret_base32),
                        str_arg("otpauth_uri", info.otpauth_uri),
                    ],
                    Vec::new(),
                ),
                Err(err) => err_frame(req_id, pb::ErrorCode::Denied, err.to_string()),
            }
        }

        admin_ops::DISCOVERY_LIST => {
            let items = runtime
                .discovery_observer()
                .discovered_endpoints()
                .into_iter()
                .map(|entry| {
                    let id = entry.split('|').next().unwrap_or(&entry).to_owned();
                    pb::Choice { id, label: entry }
                })
                .collect();
            ok_result(req_id, Vec::new(), items)
        }

        admin_ops::AUDIT_ROTATE => {
            if let Err(err_f) = require_auth(
                runtime,
                &deps.auth_window,
                AdminMutation::SetSettings,
                peer_uid,
                peer_pid,
                &req_id,
            )
            .await
            {
                return err_f;
            }
            match node
                .audit_db()
                .rotate_after_failure(*node.identity().node_id(), crate::boottime_now_ms())
            {
                Ok(archive_path) => ok_result(
                    req_id,
                    vec![str_arg("archive_path", archive_path.display().to_string())],
                    Vec::new(),
                ),
                Err(err) => err_frame(req_id, pb::ErrorCode::Denied, err.to_string()),
            }
        }

        admin_ops::AUDIT_VERIFY | admin_ops::AUDIT_LIST | admin_ops::AUDIT_EXPORT => {
            let adb = node.audit_db();
            let verify_res = adb.verify_integrity();
            let health = adb.health();
            let mut values = vec![
                bool_arg("verified", verify_res.is_ok() && !health.is_restricted()),
                str_arg("audit_health", health.as_str()),
            ];
            if let Some(msg) = health.reason() {
                values.push(str_arg("audit_health_message", msg));
            }
            if let Ok(report) = &verify_res {
                values.push(int_arg(
                    "anchor_seq",
                    i64::try_from(report.anchor_seq).unwrap_or(0),
                ));
                values.push(int_arg(
                    "entry_count",
                    i64::try_from(report.entry_count).unwrap_or(0),
                ));
                if let Some(tip) = report.tip_seq {
                    values.push(int_arg("tip_seq", i64::try_from(tip).unwrap_or(0)));
                }
            }

            if cmd.capability == admin_ops::AUDIT_VERIFY {
                return ok_result(req_id, values, Vec::new());
            }

            let limit = if cmd.capability == admin_ops::AUDIT_EXPORT {
                10_000
            } else {
                arg_int(&cmd.args, "limit")
                    .and_then(|v| usize::try_from(v).ok())
                    .unwrap_or(50)
            };
            let before_seq = arg_int(&cmd.args, "cursor")
                .and_then(|v| u64::try_from(v).ok())
                .filter(|v| *v > 0);
            match adb.list_entries(limit, before_seq) {
                Ok(entries) => {
                    if cmd.capability == admin_ops::AUDIT_EXPORT {
                        let exported = serde_json::json!(
                            entries
                                .iter()
                                .map(|e| serde_json::json!({
                                    "seq": e.seq,
                                    "capability": e.capability,
                                    "status_code": e.status_code,
                                    "recorded_at_boottime_ms": e.recorded_at_boottime_ms,
                                    "recorded_at_unix_ms": e.recorded_at_unix_ms,
                                    "actor_mode": e.actor_mode,
                                }))
                                .collect::<Vec<_>>()
                        )
                        .to_string();
                        values.push(str_arg("exported_json", exported));
                        return ok_result(req_id, values, Vec::new());
                    }
                    let items = entries
                        .into_iter()
                        .map(|e| pb::Choice {
                            id: e.seq.to_string(),
                            label: serde_json::json!({
                                "seq": e.seq,
                                "actor_node_id": hex_lower(&e.actor_node_id),
                                "capability": e.capability,
                                "status_code": e.status_code,
                                "payload_digest": hex_lower(&e.payload_digest),
                                "prev_hash": hex_lower(&e.prev_hash),
                                "entry_hash": hex_lower(&e.entry_hash),
                                "recorded_at_boottime_ms": e.recorded_at_boottime_ms,
                                "recorded_at_unix_ms": e.recorded_at_unix_ms,
                                "actor_mode": e.actor_mode,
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

    /// Sends one `pb::Frame` without waiting for a response frame.
    pub async fn send_frame(&mut self, frame: pb::Frame) -> Result<(), NodeError> {
        self.framed.send(frame).await.map_err(NodeError::Proto)
    }

    /// Reads the next incoming `pb::Frame` (such as a pushed `Event`).
    pub async fn next_frame(&mut self) -> Result<pb::Frame, NodeError> {
        match self.framed.next().await {
            Some(Ok(resp)) => Ok(resp),
            Some(Err(err)) => Err(NodeError::Proto(err)),
            None => Err(NodeError::Io(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "IPC server closed connection before responding",
            ))),
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::os::unix::fs::symlink;
    use std::os::unix::net::UnixListener as StdUnixListener;

    fn env_lookup<'a>(
        vars: &'a BTreeMap<&'static str, &'static str>,
    ) -> impl FnMut(&str) -> Option<String> + 'a {
        move |k| vars.get(k).map(|v| (*v).to_owned())
    }

    #[test]
    fn resolves_env_overrides_before_platform_defaults() {
        let vars = BTreeMap::from([
            (CONTROL_SOCK_ENV, "/tmp/custom-control.sock"),
            (ADMIN_SOCK_ENV, "/tmp/custom-admin.sock"),
            ("XDG_RUNTIME_DIR", "/run/user/1000"),
            ("HOME", "/home/alice"),
        ]);
        let paths = resolve_ipc_socket_paths_from_env("linux", 107, env_lookup(&vars)).unwrap();
        assert_eq!(paths.control, PathBuf::from("/tmp/custom-control.sock"));
        assert_eq!(paths.admin, PathBuf::from("/tmp/custom-admin.sock"));
    }

    #[test]
    fn resolves_linux_xdg_runtime_and_fallbacks() {
        let with_runtime = BTreeMap::from([
            ("XDG_RUNTIME_DIR", "/run/user/1000"),
            ("XDG_DATA_HOME", "/data"),
            ("HOME", "/home/alice"),
        ]);
        let paths =
            resolve_ipc_socket_paths_from_env("linux", 107, env_lookup(&with_runtime)).unwrap();
        assert_eq!(
            paths.control,
            PathBuf::from("/run/user/1000/ofo/control.sock")
        );
        assert_eq!(paths.admin, PathBuf::from("/run/user/1000/ofo/admin.sock"));

        let with_data_home = BTreeMap::from([("XDG_DATA_HOME", "/data"), ("HOME", "/home/alice")]);
        let paths =
            resolve_ipc_socket_paths_from_env("linux", 107, env_lookup(&with_data_home)).unwrap();
        assert_eq!(paths.control, PathBuf::from("/data/ofo/run/control.sock"));
        assert_eq!(paths.admin, PathBuf::from("/data/ofo/run/admin.sock"));

        let home_only = BTreeMap::from([("HOME", "/home/alice")]);
        let paths =
            resolve_ipc_socket_paths_from_env("linux", 107, env_lookup(&home_only)).unwrap();
        assert_eq!(
            paths.control,
            PathBuf::from("/home/alice/.local/share/ofo/run/control.sock")
        );
        assert_eq!(
            paths.admin,
            PathBuf::from("/home/alice/.local/share/ofo/run/admin.sock")
        );
    }

    #[test]
    fn resolves_macos_default_and_rejects_windows() {
        let vars = BTreeMap::from([("HOME", "/Users/alice")]);
        let paths = resolve_ipc_socket_paths_from_env("macos", 103, env_lookup(&vars)).unwrap();
        assert_eq!(
            paths.control,
            PathBuf::from("/Users/alice/Library/Application Support/ofo/run/control.sock")
        );
        assert_eq!(
            paths.admin,
            PathBuf::from("/Users/alice/Library/Application Support/ofo/run/admin.sock")
        );

        let err = resolve_ipc_socket_paths_from_env("windows", 107, env_lookup(&vars)).unwrap_err();
        assert!(err.to_string().contains("not yet supported"));
    }

    #[test]
    fn rejects_socket_path_too_long() {
        let long_path = format!("/tmp/{}.sock", "a".repeat(120));
        let err = check_unix_socket_path_len(Path::new(&long_path), 107).unwrap_err();
        assert!(err.to_string().contains("too long"));
        assert!(err.to_string().contains("max 107"));
    }

    #[test]
    fn rejects_wrong_dir_permissions_and_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let bad_dir = dir.path().join("bad");
        fs::create_dir(&bad_dir).unwrap();
        fs::set_permissions(&bad_dir, fs::Permissions::from_mode(0o755)).unwrap();
        let err = ensure_secure_ipc_dir(&bad_dir).unwrap_err();
        assert!(matches!(
            err,
            NodeError::UnsafePermissions { mode: 0o755, .. }
        ));

        let real_dir = dir.path().join("real");
        fs::create_dir(&real_dir).unwrap();
        fs::set_permissions(&real_dir, fs::Permissions::from_mode(0o700)).unwrap();
        let link_dir = dir.path().join("link");
        symlink(&real_dir, &link_dir).unwrap();
        let err = ensure_secure_ipc_dir(&link_dir).unwrap_err();
        assert!(err.to_string().contains("symlinked"));
    }

    #[tokio::test]
    async fn stale_socket_replaced_and_second_daemon_does_not_unlink_live_socket() {
        let dir = tempfile::tempdir().unwrap();
        let run_dir = dir.path().join("run");
        ensure_secure_ipc_dir(&run_dir).unwrap();
        let sock_path = run_dir.join("control.sock");

        // Create a stale socket file (no live lock held).
        {
            let _stale = StdUnixListener::bind(&sock_path).unwrap();
            drop(_stale);
        }
        assert!(sock_path.exists());

        // First daemon acquires lock, replaces stale socket, and binds securely.
        let (_listener1, guard1) = bind_secure_unix_listener(&sock_path).unwrap();
        verify_secure_ipc_socket(&sock_path).unwrap();

        // Second daemon must fail closed AND leave the first daemon's live socket intact.
        let err = bind_secure_unix_listener(&sock_path).unwrap_err();
        assert!(matches!(err, NodeError::AlreadyRunning(_)));
        assert!(sock_path.exists());
        verify_secure_ipc_socket(&sock_path).unwrap();

        drop(guard1);
        assert!(!sock_path.exists());
    }
}
