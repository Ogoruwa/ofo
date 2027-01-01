//! Cross-platform Capability adapter registry, validation, dry-run handling, and manifest generation.
//!
//! Shared security invariants (allowlist enforcement, argument validation, `file_ref` pre-checks,
//! and elevated-runner dispatch) live in this module. OS-specific execution backends live in
//! sibling modules selected at compile time via `#[cfg(target_os = "...")]`.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use ofo_catalog::{CapabilityDef, CapabilityId, ExecutionPlane, Platform};
use ofo_proto::pb;
use tokio::sync::watch;

use crate::clock::Clock;
use crate::policy::{AllowlistConfig, NodeId, PolkitPowerChecker};
use crate::process::{ProcessError, ProcessExecutor, ProcessOutcome, ProcessStatus};
use crate::stores::{FileIdentity, FileRefError, FileRefStore};

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;
#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod platform;
#[cfg(target_os = "android")]
#[path = "android.rs"]
mod platform;
#[cfg(target_os = "ios")]
#[path = "ios.rs"]
mod platform;

#[cfg(target_os = "linux")]
pub(crate) const CURRENT_PLATFORM: Platform = Platform::Linux;
#[cfg(target_os = "macos")]
pub(crate) const CURRENT_PLATFORM: Platform = Platform::MacOs;
#[cfg(target_os = "windows")]
pub(crate) const CURRENT_PLATFORM: Platform = Platform::Windows;
#[cfg(target_os = "android")]
pub(crate) const CURRENT_PLATFORM: Platform = Platform::Android;
#[cfg(target_os = "ios")]
pub(crate) const CURRENT_PLATFORM: Platform = Platform::Ios;

#[derive(Debug, Clone)]
pub struct SystemPaths {
    pub power_supply_dir: PathBuf,
    pub meminfo_path: PathBuf,
    pub uptime_path: PathBuf,
    pub disk_stat_path: PathBuf,
}

impl Default for SystemPaths {
    fn default() -> Self {
        let disk_stat_path = if cfg!(target_os = "android") {
            // Do not hardcode `/data` on Android (SELinux may deny listing/statting it for app UIDs).
            // Embedded callers override this with the app-private `data_dir` via `with_system_paths`.
            std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
        } else {
            PathBuf::from("/")
        };
        Self {
            power_supply_dir: PathBuf::from("/sys/class/power_supply"),
            meminfo_path: PathBuf::from("/proc/meminfo"),
            uptime_path: PathBuf::from("/proc/uptime"),
            disk_stat_path,
        }
    }
}

/// Shared execution environment passed to adapters.
pub struct ExecutionContext<'a> {
    pub controller_node_id: NodeId,
    pub request_id: &'a [u8],
    pub dry_run: bool,
    pub clock: &'a dyn Clock,
    pub file_refs: &'a Mutex<FileRefStore>,
    pub cancel_rx: watch::Receiver<bool>,
}

/// Error returned before or during adapter validation/execution.
#[derive(Debug, Clone)]
pub struct AdapterFailure {
    pub code: pb::ErrorCode,
    pub message: String,
}

impl AdapterFailure {
    pub fn new(code: pb::ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// Hook for `ExecutionPlane::ElevatedRunner` capabilities (`pkg.install`, `service.restart`)
/// wired to `ofo-elevate` or mocked in unit tests.
pub trait ElevatedExecutor: Send + Sync {
    fn is_available(&self) -> bool;
    fn execute<'a>(
        &'a self,
        def: &'static CapabilityDef,
        args: &'a [pb::Arg],
        ctx: ExecutionContext<'a>,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<pb::Result, AdapterFailure>> + Send + 'a>,
    >;
}

/// Hook for `device.ring` on platforms whose alarm/audio APIs live outside Rust
/// (Android `MediaPlayer` with `USAGE_ALARM`, iOS `AVAudioSession.playback`).
pub trait DeviceRingHook: Send + Sync {
    fn start_ring(&self, duration_secs: u32) -> Result<(), String>;
    fn stop_ring(&self);
}

/// Hook for system audio volume/mute and global media transport controls on platforms whose
/// audio APIs live outside Rust (Android `AudioManager`).
pub trait AudioMediaHook: Send + Sync {
    fn set_muted(&self, muted: bool) -> Result<(), String>;
    fn set_volume_percent(&self, percent: u32) -> Result<(), String>;
    fn step_volume_percent(&self, delta: i32) -> Result<(), String>;
    fn media_action(&self, action: &str) -> Result<(), String>;
}

/// Registry of user-session Capability adapters for the current platform.
pub struct AdapterRegistry {
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) executor: ProcessExecutor,
    pub(crate) allowlists: Arc<AllowlistConfig>,
    pub(crate) polkit: Arc<dyn PolkitPowerChecker>,
    pub(crate) elevated: Option<Arc<dyn ElevatedExecutor>>,
    pub(crate) ring_hook: Option<Arc<dyn DeviceRingHook>>,
    pub(crate) audio_media_hook: Option<Arc<dyn AudioMediaHook>>,
    pub(crate) paths: SystemPaths,
}

impl AdapterRegistry {
    pub fn new(
        executor: ProcessExecutor,
        allowlists: Arc<AllowlistConfig>,
        polkit: Arc<dyn PolkitPowerChecker>,
    ) -> Self {
        Self {
            executor,
            allowlists,
            polkit,
            elevated: None,
            ring_hook: None,
            audio_media_hook: None,
            paths: SystemPaths::default(),
        }
    }

    pub fn with_system_paths(mut self, paths: SystemPaths) -> Self {
        self.paths = paths;
        self
    }

    pub fn with_elevated_executor(mut self, elevated: Arc<dyn ElevatedExecutor>) -> Self {
        self.elevated = Some(elevated);
        self
    }

    /// Registers a platform-native `device.ring` hook (used on Android and iOS).
    pub fn with_device_ring_hook(mut self, hook: Arc<dyn DeviceRingHook>) -> Self {
        self.ring_hook = Some(hook);
        self
    }

    /// Registers a platform-native audio volume/mute & media transport hook (used on Android).
    pub fn with_audio_media_hook(mut self, hook: Arc<dyn AudioMediaHook>) -> Self {
        self.audio_media_hook = Some(hook);
        self
    }

    pub fn allowlists(&self) -> &AllowlistConfig {
        &self.allowlists
    }

    pub fn is_prerequisite_ready(&self, def: &CapabilityDef) -> bool {
        if def.cap_id != CapabilityId::ControlKill && !platform::is_implemented(def.cap_id) {
            return false;
        }
        #[cfg(any(target_os = "android", target_os = "ios"))]
        if def.cap_id == CapabilityId::DeviceRing && self.ring_hook.is_none() {
            return false;
        }
        #[cfg(target_os = "android")]
        if matches!(
            def.cap_id,
            CapabilityId::AudioMute
                | CapabilityId::AudioVolumeSet
                | CapabilityId::AudioVolumeStep
                | CapabilityId::MediaNext
                | CapabilityId::MediaPause
                | CapabilityId::MediaPrevious
                | CapabilityId::MediaResume
        ) && self.audio_media_hook.is_none()
        {
            return false;
        }
        match def.execution_plane {
            ExecutionPlane::UserSession => true,
            ExecutionPlane::Polkit => self.polkit.is_power_rule_active(),
            ExecutionPlane::ElevatedRunner => {
                self.elevated.as_ref().is_some_and(|e| e.is_available())
            }
        }
    }

    /// Shared `device.ring` runner backed by a platform-native [`DeviceRingHook`].
    ///
    /// Checks cancellation before starting, guarantees `stop_ring()` on timeout, cancel,
    /// Tier 9 `control.kill`, or abrupt future drop, and runs hook calls off the Tokio worker.
    #[cfg_attr(not(any(target_os = "android", target_os = "ios")), allow(dead_code))]
    pub(crate) async fn run_device_ring_via_hook(
        &self,
        args: &[pb::Arg],
        ctx: &ExecutionContext<'_>,
    ) -> Result<pb::Result, AdapterFailure> {
        let Some(hook) = self.ring_hook.clone() else {
            return Err(AdapterFailure::new(
                pb::ErrorCode::UnknownCapability,
                "device.ring is not wired to a native audio hook on this platform.",
            ));
        };
        let raw_seconds = get_int_arg(args, ofo_catalog::constants::DEVICE_RING_ARG_SECONDS)?;
        let is_finish = raw_seconds == ofo_catalog::constants::DEVICE_RING_FINISH_SENTINEL;
        let hook_seconds = if is_finish {
            ofo_catalog::constants::DEVICE_RING_FINISH_SENTINEL as u32
        } else {
            raw_seconds.clamp(
                ofo_catalog::constants::DEVICE_RING_MIN_SECS,
                ofo_catalog::constants::DEVICE_RING_MAX_SECS,
            ) as u32
        };
        let wait_secs = if is_finish {
            ofo_catalog::constants::DEVICE_RING_MAX_SECS as u64
        } else {
            u64::from(hook_seconds)
        };
        if *ctx.cancel_rx.borrow() {
            return Ok(status_result(ctx.request_id, pb::Status::Cancelled));
        }

        let start_hook = Arc::clone(&hook);
        let start_res = tokio::task::spawn_blocking(move || start_hook.start_ring(hook_seconds))
            .await
            .map_err(|e| {
                AdapterFailure::new(pb::ErrorCode::Denied, format!("ring task failed: {e}"))
            })?;
        start_res.map_err(|e| AdapterFailure::new(pb::ErrorCode::Denied, e))?;

        struct StopOnDrop {
            hook: Arc<dyn DeviceRingHook>,
            stopped: bool,
        }
        impl Drop for StopOnDrop {
            fn drop(&mut self) {
                if !self.stopped {
                    self.stopped = true;
                    let h = Arc::clone(&self.hook);
                    // Spawn off the current executor thread if possible, otherwise stop inline.
                    if let Ok(rt) = tokio::runtime::Handle::try_current() {
                        rt.spawn_blocking(move || h.stop_ring());
                    } else {
                        h.stop_ring();
                    }
                }
            }
        }
        let mut guard = StopOnDrop {
            hook: Arc::clone(&hook),
            stopped: false,
        };

        let mut cancel_rx = ctx.cancel_rx.clone();
        let status = tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(wait_secs)) => pb::Status::Ok,
            changed = cancel_rx.changed() => {
                if changed.is_ok() && *cancel_rx.borrow() {
                    pb::Status::Cancelled
                } else {
                    pb::Status::Ok
                }
            }
        };

        guard.stopped = true;
        let stop_hook = Arc::clone(&hook);
        let _ = tokio::task::spawn_blocking(move || stop_hook.stop_ring()).await;
        Ok(status_result(ctx.request_id, status))
    }

    /// Shared audio volume/mute and media transport runner backed by [`AudioMediaHook`].
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pub(crate) async fn run_audio_media_via_hook(
        &self,
        cap_id: CapabilityId,
        args: &[pb::Arg],
        ctx: &ExecutionContext<'_>,
    ) -> Result<pb::Result, AdapterFailure> {
        let Some(hook) = self.audio_media_hook.clone() else {
            return Err(AdapterFailure::new(
                pb::ErrorCode::UnknownCapability,
                "Audio and media controls are not wired on this platform.",
            ));
        };
        let res = match cap_id {
            CapabilityId::AudioMute => {
                let muted = get_bool_arg(args, "muted")?;
                tokio::task::spawn_blocking(move || hook.set_muted(muted)).await
            }
            CapabilityId::AudioVolumeSet => {
                let percent = get_int_arg(args, "percent")?.clamp(0, 100) as u32;
                tokio::task::spawn_blocking(move || hook.set_volume_percent(percent)).await
            }
            CapabilityId::AudioVolumeStep => {
                let delta = get_int_arg(args, "delta")?.clamp(-100, 100) as i32;
                if delta == 0 {
                    return Ok(status_result(ctx.request_id, pb::Status::Ok));
                }
                tokio::task::spawn_blocking(move || hook.step_volume_percent(delta)).await
            }
            CapabilityId::MediaResume => {
                tokio::task::spawn_blocking(move || hook.media_action("play")).await
            }
            CapabilityId::MediaPause => {
                tokio::task::spawn_blocking(move || hook.media_action("pause")).await
            }
            CapabilityId::MediaNext => {
                tokio::task::spawn_blocking(move || hook.media_action("next")).await
            }
            CapabilityId::MediaPrevious => {
                tokio::task::spawn_blocking(move || hook.media_action("previous")).await
            }
            _ => {
                return Err(AdapterFailure::new(
                    pb::ErrorCode::UnknownCapability,
                    "Unsupported audio/media capability.",
                ));
            }
        };
        let inner = res.map_err(|e| {
            AdapterFailure::new(
                pb::ErrorCode::Denied,
                format!("audio/media task failed: {e}"),
            )
        })?;
        inner.map_err(|e| AdapterFailure::new(pb::ErrorCode::Denied, e))?;
        Ok(status_result(ctx.request_id, pb::Status::Ok))
    }

    pub fn choices_for(&self, cap_id: CapabilityId, arg_name: &str) -> Vec<pb::Choice> {
        match (cap_id, arg_name) {
            (CapabilityId::AppLaunch | CapabilityId::AppClose, "app_id") => self
                .allowlists
                .apps
                .iter()
                .map(|a| pb::Choice {
                    id: a.id.clone(),
                    label: a.label.clone(),
                })
                .collect(),
            (CapabilityId::ServiceStatus, "service_id") => self
                .allowlists
                .services
                .iter()
                .map(|s| pb::Choice {
                    id: s.id.clone(),
                    label: s.label.clone(),
                })
                .collect(),
            (CapabilityId::NetCheck, "check_id") => self
                .allowlists
                .net_checks
                .iter()
                .map(|n| pb::Choice {
                    id: n.id.clone(),
                    label: n.label.clone(),
                })
                .collect(),
            (CapabilityId::FilesSearch, "folder_id") => self
                .allowlists
                .search_folders
                .iter()
                .map(|f| pb::Choice {
                    id: f.id.clone(),
                    label: f.label.clone(),
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    pub fn is_choice_allowed(&self, cap_id: CapabilityId, arg_name: &str, value: &str) -> bool {
        match (cap_id, arg_name) {
            (CapabilityId::AppLaunch | CapabilityId::AppClose, "app_id") => {
                self.allowlists.find_app(value).is_some()
            }
            (CapabilityId::ServiceStatus, "service_id") => self
                .allowlists
                .find_service(value)
                .is_some_and(crate::policy::ServiceEntry::has_safe_unit_name),
            (CapabilityId::NetCheck, "check_id") => self.allowlists.find_net_check(value).is_some(),
            (CapabilityId::FilesSearch, "folder_id") => {
                self.allowlists.find_folder(value).is_some()
            }
            (CapabilityId::PkgInstall | CapabilityId::ServiceRestart, _) => {
                self.elevated.as_ref().is_some_and(|e| e.is_available())
            }
            _ => false,
        }
    }

    /// Builds the Target `pb::CapabilityList` reflecting active prerequisites and allowlists.
    pub fn build_manifest(&self) -> pb::CapabilityList {
        ofo_catalog::build_proto_manifest(
            CURRENT_PLATFORM,
            |def| self.is_prerequisite_ready(def),
            |cap, arg| self.choices_for(cap, arg),
        )
    }

    /// Validates arguments, prerequisites, allowlisted choices, and `file_ref` pre-checks.
    pub fn validate_step(
        &self,
        controller_node_id: &NodeId,
        def: &'static CapabilityDef,
        args: &[pb::Arg],
        clock: &dyn Clock,
        file_refs: &Mutex<FileRefStore>,
    ) -> Result<(), AdapterFailure> {
        if !def.supports_platform(CURRENT_PLATFORM) {
            return Err(AdapterFailure::new(
                pb::ErrorCode::UnknownCapability,
                format!("{} is not supported on this device.", def.id),
            ));
        }

        if !self.is_prerequisite_ready(def) {
            let msg = match def.execution_plane {
                ExecutionPlane::Polkit => {
                    "Power control is disabled because the local polkit rule is not active."
                }
                ExecutionPlane::ElevatedRunner => {
                    "Elevated actions are not available on this target."
                }
                ExecutionPlane::UserSession => "This action is unavailable on this target.",
            };
            return Err(AdapterFailure::new(pb::ErrorCode::Denied, msg));
        }

        def.validate_proto_args_with_choices(args, |arg_name, value| {
            self.is_choice_allowed(def.cap_id, arg_name, value)
        })
        .map_err(|err| AdapterFailure::new(pb::ErrorCode::InvalidArgs, err.to_string()))?;

        // Pre-validate `file_ref` without consuming it so invalid references fail before confirmation.
        if matches!(
            def.cap_id,
            CapabilityId::FilesTrash | CapabilityId::FilesDelete
        ) {
            let token = extract_file_ref(args)?;
            let allowed_dirs = if def.cap_id == CapabilityId::FilesTrash {
                &self.allowlists.trash_dirs
            } else {
                &self.allowlists.delete_dirs
            };
            let mut store = file_refs.lock().expect("file_refs mutex poisoned");
            store
                .peek_valid(controller_node_id, &token, clock.now_ms(), allowed_dirs)
                .map_err(map_file_ref_err)?;
        }

        Ok(())
    }

    /// Executes one validated `Capability` step.
    pub async fn execute_step(
        &self,
        def: &'static CapabilityDef,
        args: &[pb::Arg],
        ctx: ExecutionContext<'_>,
    ) -> Result<pb::Result, AdapterFailure> {
        if ctx.dry_run {
            return self.execute_dry_run(def, args, &ctx);
        }

        if def.execution_plane == ExecutionPlane::ElevatedRunner {
            let Some(elevated) = &self.elevated else {
                return Err(AdapterFailure::new(
                    pb::ErrorCode::Denied,
                    "Elevated actions are not available on this target.",
                ));
            };
            return elevated.execute(def, args, ctx).await;
        }

        let timeout = Duration::from_millis(u64::from(def.timeout_ms));
        platform::execute_platform_step(self, def, args, timeout, ctx).await
    }

    fn execute_dry_run(
        &self,
        def: &'static CapabilityDef,
        args: &[pb::Arg],
        ctx: &ExecutionContext<'_>,
    ) -> Result<pb::Result, AdapterFailure> {
        // Re-validate file_ref without consuming or modifying disk.
        self.validate_step(&ctx.controller_node_id, def, args, ctx.clock, ctx.file_refs)?;
        Ok(ok_result(
            ctx.request_id,
            vec![arg_bool("dry_run", true), arg_string("capability", def.id)],
        ))
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub(crate) fn run_device_battery(
        &self,
        ctx: &ExecutionContext<'_>,
    ) -> Result<pb::Result, AdapterFailure> {
        let entries = match std::fs::read_dir(&self.paths.power_supply_dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
                return Err(AdapterFailure::new(
                    pb::ErrorCode::Denied,
                    "Battery sysfs information is not readable by this app process.",
                ));
            }
            Err(_) => {
                return Ok(ok_result(
                    ctx.request_id,
                    vec![arg_bool("has_battery", false)],
                ));
            }
        };

        let mut supplies: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
        supplies.sort();

        for path in supplies {
            let kind = std::fs::read_to_string(path.join("type")).unwrap_or_default();
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            if kind.trim() != "Battery" && !name.starts_with("BAT") {
                continue;
            }
            // Skip peripheral batteries (wireless mice/keyboards) marked `scope = Device`.
            let scope = std::fs::read_to_string(path.join("scope")).unwrap_or_default();
            if scope.trim().eq_ignore_ascii_case("Device") {
                continue;
            }
            let cap_raw = std::fs::read_to_string(path.join("capacity")).ok();
            let percent = cap_raw
                .and_then(|s| s.trim().parse::<i64>().ok())
                .unwrap_or(-1);
            let status = std::fs::read_to_string(path.join("status"))
                .map(|s| s.trim().to_owned())
                .unwrap_or_else(|_| "Unknown".to_owned());
            let charging = status.eq_ignore_ascii_case("Charging");

            return Ok(ok_result(
                ctx.request_id,
                vec![
                    arg_bool("has_battery", true),
                    arg_int("percent", percent),
                    arg_string("status", status),
                    arg_bool("charging", charging),
                ],
            ));
        }

        Ok(ok_result(
            ctx.request_id,
            vec![arg_bool("has_battery", false)],
        ))
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub(crate) fn run_device_status(&self, ctx: &ExecutionContext<'_>) -> pb::Result {
        let (mem_total_bytes, mem_available_bytes) = parse_meminfo(&self.paths.meminfo_path);
        let uptime_seconds = parse_uptime_seconds(&self.paths.uptime_path);
        let (disk_total_bytes, disk_available_bytes) = read_disk_stats(&self.paths.disk_stat_path);

        ok_result(
            ctx.request_id,
            vec![
                arg_int("uptime_seconds", uptime_seconds),
                arg_int("mem_total_bytes", mem_total_bytes),
                arg_int("mem_available_bytes", mem_available_bytes),
                arg_int("disk_total_bytes", disk_total_bytes),
                arg_int("disk_available_bytes", disk_available_bytes),
            ],
        )
    }

    #[cfg_attr(not(any(target_os = "linux", target_os = "android")), allow(dead_code))]
    pub(crate) async fn run_net_check(
        &self,
        args: &[pb::Arg],
        timeout: Duration,
        ctx: &ExecutionContext<'_>,
    ) -> Result<pb::Result, AdapterFailure> {
        let check_id = get_str_arg(args, "check_id")?;
        let Some(entry) = self.allowlists.find_net_check(check_id).cloned() else {
            return Err(AdapterFailure::new(
                pb::ErrorCode::InvalidArgs,
                "Unknown network check target.",
            ));
        };

        let mut cancel_rx = ctx.cancel_rx.clone();
        let host = entry.host.clone();
        let port = entry.port;
        let check_fut = async move {
            let start = Instant::now();
            let addrs: Vec<_> = match tokio::net::lookup_host((host.as_str(), port)).await {
                Ok(iter) => iter.collect(),
                Err(err) => {
                    return (
                        false,
                        i64::try_from(start.elapsed().as_millis()).unwrap_or(0),
                        format!("DNS lookup failed: {err}"),
                    );
                }
            };
            if addrs.is_empty() {
                return (false, 0, "No socket addresses resolved.".to_owned());
            }
            let per_addr_timeout = Duration::from_secs(3);
            let mut last_err = String::from("Connection failed");
            for addr in addrs {
                match tokio::time::timeout(per_addr_timeout, tokio::net::TcpStream::connect(&addr))
                    .await
                {
                    Ok(Ok(_)) => {
                        let ms = i64::try_from(start.elapsed().as_millis()).unwrap_or(0);
                        return (true, ms, "connected".to_owned());
                    }
                    Ok(Err(err)) => {
                        last_err = err.to_string();
                    }
                    Err(_) => {
                        last_err = format!("TCP connect to {addr} timed out");
                    }
                }
            }
            let ms = i64::try_from(start.elapsed().as_millis()).unwrap_or(0);
            (false, ms, last_err)
        };

        tokio::select! {
            res = tokio::time::timeout(timeout, check_fut) => {
                match res {
                    Ok((reachable, latency_ms, detail)) => Ok(ok_result(
                        ctx.request_id,
                        vec![
                            arg_string("check_id", check_id),
                            arg_bool("reachable", reachable),
                            arg_int("latency_ms", latency_ms),
                            arg_string("detail", detail),
                        ],
                    )),
                    Err(_) => Ok(status_result(ctx.request_id, pb::Status::TimedOut)),
                }
            }
            _ = wait_cancelled(&mut cancel_rx) => {
                Ok(status_result(ctx.request_id, pb::Status::Cancelled))
            }
        }
    }

    #[cfg_attr(not(any(target_os = "linux", target_os = "android")), allow(dead_code))]
    pub(crate) fn run_files_search(
        &self,
        args: &[pb::Arg],
        ctx: &ExecutionContext<'_>,
    ) -> Result<pb::Result, AdapterFailure> {
        let query = get_str_arg(args, "query")?.to_lowercase();
        let folder_id = match args.iter().find(|a| a.name == "folder_id") {
            Some(a) => match &a.value {
                Some(pb::arg::Value::StringValue(s)) => Some(s.as_str()),
                _ => {
                    return Err(AdapterFailure::new(
                        pb::ErrorCode::InvalidArgs,
                        "Argument `folder_id` must be a string.",
                    ));
                }
            },
            None => None,
        };
        let limit = get_int_arg(args, "limit")?.clamp(1, 100) as usize;

        let roots: Vec<PathBuf> = if let Some(fid) = folder_id {
            let Some(folder) = self.allowlists.find_folder(fid) else {
                return Err(AdapterFailure::new(
                    pb::ErrorCode::InvalidArgs,
                    "Unknown folder identifier.",
                ));
            };
            vec![folder.path.clone()]
        } else {
            self.allowlists
                .search_folders
                .iter()
                .map(|f| f.path.clone())
                .collect()
        };

        const MAX_ENTRIES_SCANNED: usize = 10_000;
        let mut found: Vec<(PathBuf, FileIdentity, String, u64, i64)> = Vec::new();
        let mut scanned = 0usize;
        let mut cancelled = false;

        'roots: for root in roots {
            let Ok(canon_root) = std::fs::canonicalize(&root) else {
                continue;
            };
            if !canon_root.is_dir() {
                continue;
            }
            let mut queue = VecDeque::new();
            queue.push_back((canon_root.clone(), 0usize));

            while let Some((dir, depth)) = queue.pop_front() {
                if found.len() >= limit || scanned >= MAX_ENTRIES_SCANNED {
                    break 'roots;
                }
                if *ctx.cancel_rx.borrow() {
                    cancelled = true;
                    break 'roots;
                }
                let Ok(entries) = std::fs::read_dir(&dir) else {
                    continue;
                };
                for entry in entries.filter_map(Result::ok) {
                    if found.len() >= limit || scanned >= MAX_ENTRIES_SCANNED {
                        break 'roots;
                    }
                    scanned += 1;
                    if scanned.is_multiple_of(256) && *ctx.cancel_rx.borrow() {
                        cancelled = true;
                        break 'roots;
                    }
                    let path = entry.path();
                    let Ok(meta) = std::fs::symlink_metadata(&path) else {
                        continue;
                    };
                    let ft = meta.file_type();
                    if ft.is_symlink() {
                        // Never follow symlinked directories or files across roots.
                        continue;
                    }
                    if ft.is_dir() {
                        if depth < 8 {
                            queue.push_back((path, depth + 1));
                        }
                        continue;
                    }
                    if !ft.is_file() {
                        continue;
                    }
                    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                        continue;
                    };
                    if !query.is_empty() && !name.to_lowercase().contains(&query) {
                        continue;
                    }
                    let Ok(canon_file) = std::fs::canonicalize(&path) else {
                        continue;
                    };
                    if !canon_file.starts_with(&canon_root) {
                        continue;
                    }
                    let Ok(identity) = FileIdentity::from_regular_file_no_follow(&canon_file)
                    else {
                        continue;
                    };
                    let modified_unix_ms = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .and_then(|d| i64::try_from(d.as_millis()).ok())
                        .unwrap_or(0);
                    found.push((
                        canon_file,
                        identity,
                        name.to_owned(),
                        meta.len(),
                        modified_unix_ms,
                    ));
                }
            }
        }

        if cancelled {
            return Ok(status_result(ctx.request_id, pb::Status::Cancelled));
        }

        // Acquire `file_refs` only after the filesystem walk completes.
        let now_ms = ctx.clock.now_ms();
        let mut store = ctx.file_refs.lock().expect("file_refs mutex poisoned");
        let mut matches = Vec::with_capacity(found.len());
        for (canon_file, identity, name, size, modified_unix_ms) in found {
            let Ok(file_ref) = store.issue(ctx.controller_node_id, canon_file, identity, now_ms)
            else {
                continue;
            };
            matches.push(pb::FileEntry {
                file_ref: file_ref.to_vec(),
                name,
                size,
                modified_unix_ms,
            });
        }

        Ok(pb::Result {
            request_id: ctx.request_id.to_vec(),
            status: pb::Status::Ok as i32,
            values: Vec::new(),
            files: matches,
            items: Vec::new(),
            pending_request_ids: Vec::new(),
        })
    }

    #[cfg_attr(not(any(target_os = "linux", target_os = "android")), allow(dead_code))]
    pub(crate) fn run_files_delete(
        &self,
        args: &[pb::Arg],
        ctx: &ExecutionContext<'_>,
    ) -> Result<pb::Result, AdapterFailure> {
        let token = extract_file_ref(args)?;
        let entry = {
            let mut store = ctx.file_refs.lock().expect("file_refs mutex poisoned");
            store
                .consume_and_validate(
                    &ctx.controller_node_id,
                    &token,
                    ctx.clock.now_ms(),
                    &self.allowlists.delete_dirs,
                )
                .map_err(map_file_ref_err)?
        };

        #[cfg(unix)]
        {
            use rustix::fs::{AtFlags, CWD, FileType, Mode, OFlags, fstat, openat, unlinkat};
            let Some(parent) = entry.canonical_path.parent() else {
                return Err(AdapterFailure::new(
                    pb::ErrorCode::Denied,
                    "Target file has no valid parent directory.",
                ));
            };
            let Some(file_name) = entry.canonical_path.file_name() else {
                return Err(AdapterFailure::new(
                    pb::ErrorCode::Denied,
                    "Target file has no valid file name.",
                ));
            };
            let parent_fd = openat(
                CWD,
                parent,
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
                Mode::empty(),
            )
            .map_err(|err| {
                AdapterFailure::new(
                    pb::ErrorCode::Denied,
                    format!("Could not open parent directory safely: {err}"),
                )
            })?;
            let file_fd = openat(
                &parent_fd,
                file_name,
                OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
                Mode::empty(),
            )
            .map_err(|err| {
                AdapterFailure::new(
                    pb::ErrorCode::Denied,
                    format!("Could not open target file safely: {err}"),
                )
            })?;
            let stat = fstat(&file_fd).map_err(|err| {
                AdapterFailure::new(
                    pb::ErrorCode::Denied,
                    format!("Could not verify target file metadata: {err}"),
                )
            })?;
            if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile
                || stat.st_dev != entry.identity.dev
                || stat.st_ino != entry.identity.ino
            {
                return Err(AdapterFailure::new(
                    pb::ErrorCode::Denied,
                    "Target file changed before deletion.",
                ));
            }
            drop(file_fd);
            match unlinkat(&parent_fd, file_name, AtFlags::empty()) {
                Ok(()) => Ok(status_result(ctx.request_id, pb::Status::Ok)),
                Err(err) => Err(AdapterFailure::new(
                    pb::ErrorCode::Denied,
                    format!("Could not delete target file: {err}"),
                )),
            }
        }
        #[cfg(not(unix))]
        {
            // Re-verify single regular file identity immediately before unlink.
            let current = FileIdentity::from_regular_file_no_follow(&entry.canonical_path)
                .map_err(map_file_ref_err)?;
            if current != entry.identity {
                return Err(AdapterFailure::new(
                    pb::ErrorCode::Denied,
                    "Target file changed before deletion.",
                ));
            }
            match std::fs::remove_file(&entry.canonical_path) {
                Ok(()) => Ok(status_result(ctx.request_id, pb::Status::Ok)),
                Err(err) => Err(AdapterFailure::new(
                    pb::ErrorCode::Denied,
                    format!("Could not delete target file: {err}"),
                )),
            }
        }
    }

    #[cfg_attr(not(any(target_os = "linux", target_os = "android")), allow(dead_code))]
    pub(crate) fn run_app_list(&self, ctx: &ExecutionContext<'_>) -> pb::Result {
        let items = self
            .allowlists
            .apps
            .iter()
            .map(|a| pb::Choice {
                id: a.id.clone(),
                label: a.label.clone(),
            })
            .collect();
        pb::Result {
            request_id: ctx.request_id.to_vec(),
            status: pb::Status::Ok as i32,
            values: Vec::new(),
            files: Vec::new(),
            items,
            pending_request_ids: Vec::new(),
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn parse_meminfo(path: &Path) -> (i64, i64) {
    let Ok(contents) = std::fs::read_to_string(path) else {
        return (0, 0);
    };
    let mut total_kb = 0i64;
    let mut avail_kb = None;
    let mut free_kb = 0i64;
    for line in contents.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kb = parse_kb_value(rest);
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            avail_kb = Some(parse_kb_value(rest));
        } else if let Some(rest) = line.strip_prefix("MemFree:") {
            free_kb = parse_kb_value(rest);
        }
    }
    let avail = avail_kb.unwrap_or(free_kb);
    (total_kb.saturating_mul(1024), avail.saturating_mul(1024))
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn parse_kb_value(rest: &str) -> i64 {
    rest.split_whitespace()
        .next()
        .and_then(|num| num.parse::<i64>().ok())
        .unwrap_or(0)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn parse_uptime_seconds(path: &Path) -> i64 {
    let Ok(contents) = std::fs::read_to_string(path) else {
        return 0;
    };
    contents
        .split_whitespace()
        .next()
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|secs| secs.is_finite() && *secs >= 0.0)
        .map(|secs| secs as i64)
        .unwrap_or(0)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn read_disk_stats(path: &Path) -> (i64, i64) {
    let Ok(stat) = rustix::fs::statvfs(path) else {
        return (0, 0);
    };
    let block_size = if stat.f_frsize > 0 {
        stat.f_frsize
    } else {
        stat.f_bsize
    };
    let total = i64::try_from(stat.f_blocks.saturating_mul(block_size)).unwrap_or(i64::MAX);
    let avail = i64::try_from(stat.f_bavail.saturating_mul(block_size)).unwrap_or(i64::MAX);
    (total, avail)
}

pub(crate) fn ok_result(request_id: &[u8], values: Vec<pb::Arg>) -> pb::Result {
    pb::Result {
        request_id: request_id.to_vec(),
        status: pb::Status::Ok as i32,
        values,
        files: Vec::new(),
        items: Vec::new(),
        pending_request_ids: Vec::new(),
    }
}

pub(crate) fn status_result(request_id: &[u8], status: pb::Status) -> pb::Result {
    pb::Result {
        request_id: request_id.to_vec(),
        status: status as i32,
        values: Vec::new(),
        files: Vec::new(),
        items: Vec::new(),
        pending_request_ids: Vec::new(),
    }
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn map_outcome_to_result(request_id: &[u8], outcome: ProcessOutcome) -> pb::Result {
    let status = match outcome.status {
        ProcessStatus::Exited(0) => pb::Status::Ok,
        ProcessStatus::Exited(_) => pb::Status::Failed,
        ProcessStatus::TimedOut => pb::Status::TimedOut,
        ProcessStatus::Cancelled => pb::Status::Cancelled,
    };
    status_result(request_id, status)
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn map_process_err(err: ProcessError) -> AdapterFailure {
    match &err {
        ProcessError::Spawn { source, program }
            if source.kind() == std::io::ErrorKind::NotFound =>
        {
            AdapterFailure::new(
                pb::ErrorCode::UnknownCapability,
                format!("Required system tool `{program}` is not installed on this target."),
            )
        }
        _ => AdapterFailure::new(
            pb::ErrorCode::Denied,
            format!("Action could not run on this target: {err}"),
        ),
    }
}

pub(crate) fn map_file_ref_err(err: FileRefError) -> AdapterFailure {
    let code = match err {
        FileRefError::NotFound | FileRefError::Expired => pb::ErrorCode::InvalidArgs,
        FileRefError::OutsideAllowlist
        | FileRefError::DirectoryNotAllowed
        | FileRefError::NotRegularFile
        | FileRefError::IdentityMismatch
        | FileRefError::FileUnavailable => pb::ErrorCode::Denied,
        FileRefError::RngFailed => pb::ErrorCode::Denied,
    };
    AdapterFailure::new(code, err.to_string())
}

pub(crate) fn extract_file_ref(args: &[pb::Arg]) -> Result<[u8; 16], AdapterFailure> {
    let raw = args
        .iter()
        .find(|a| a.name == "file_ref")
        .and_then(|a| match &a.value {
            Some(pb::arg::Value::BytesValue(b)) => Some(b.as_slice()),
            _ => None,
        })
        .ok_or_else(|| AdapterFailure::new(pb::ErrorCode::InvalidArgs, "Missing file_ref."))?;
    <[u8; 16]>::try_from(raw).map_err(|_| {
        AdapterFailure::new(
            pb::ErrorCode::InvalidArgs,
            "Invalid file_ref length; expected 16 bytes.",
        )
    })
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn get_str_arg<'a>(args: &'a [pb::Arg], name: &str) -> Result<&'a str, AdapterFailure> {
    args.iter()
        .find(|a| a.name == name)
        .and_then(|a| match &a.value {
            Some(pb::arg::Value::StringValue(s)) => Some(s.as_str()),
            _ => None,
        })
        .ok_or_else(|| {
            AdapterFailure::new(
                pb::ErrorCode::InvalidArgs,
                format!("Missing string argument `{name}`."),
            )
        })
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn get_int_arg(args: &[pb::Arg], name: &str) -> Result<i64, AdapterFailure> {
    args.iter()
        .find(|a| a.name == name)
        .and_then(|a| match &a.value {
            Some(pb::arg::Value::IntValue(n)) => Some(*n),
            _ => None,
        })
        .ok_or_else(|| {
            AdapterFailure::new(
                pb::ErrorCode::InvalidArgs,
                format!("Missing integer argument `{name}`."),
            )
        })
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn get_bool_arg(args: &[pb::Arg], name: &str) -> Result<bool, AdapterFailure> {
    args.iter()
        .find(|a| a.name == name)
        .and_then(|a| match &a.value {
            Some(pb::arg::Value::BoolValue(b)) => Some(*b),
            _ => None,
        })
        .ok_or_else(|| {
            AdapterFailure::new(
                pb::ErrorCode::InvalidArgs,
                format!("Missing boolean argument `{name}`."),
            )
        })
}

pub(crate) fn arg_string(name: &str, val: impl Into<String>) -> pb::Arg {
    pb::Arg {
        name: name.to_owned(),
        value: Some(pb::arg::Value::StringValue(val.into())),
    }
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn arg_int(name: &str, val: i64) -> pb::Arg {
    pb::Arg {
        name: name.to_owned(),
        value: Some(pb::arg::Value::IntValue(val)),
    }
}

pub(crate) fn arg_bool(name: &str, val: bool) -> pb::Arg {
    pb::Arg {
        name: name.to_owned(),
        value: Some(pb::arg::Value::BoolValue(val)),
    }
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn truncate_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut idx = max_bytes;
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    &s[..idx]
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) async fn wait_cancelled(cancel_rx: &mut watch::Receiver<bool>) {
    while !*cancel_rx.borrow() {
        if cancel_rx.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}
