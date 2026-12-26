//! Linux user-session Capability adapters, dry-run handling, and manifest generation.

use std::collections::VecDeque;
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use ofo_catalog::{CapabilityDef, CapabilityId, ExecutionPlane, Platform};
use ofo_proto::pb;
use tokio::sync::watch;

use crate::clock::Clock;
use crate::policy::{AllowlistConfig, NodeId, PolkitPowerChecker};
use crate::process::{CommandSpec, ProcessError, ProcessExecutor, ProcessOutcome, ProcessStatus};
use crate::stores::{FileIdentity, FileRefError, FileRefStore};

#[derive(Debug, Clone)]
pub struct SystemPaths {
    pub power_supply_dir: PathBuf,
    pub meminfo_path: PathBuf,
    pub uptime_path: PathBuf,
    pub disk_stat_path: PathBuf,
}

impl Default for SystemPaths {
    fn default() -> Self {
        Self {
            power_supply_dir: PathBuf::from("/sys/class/power_supply"),
            meminfo_path: PathBuf::from("/proc/meminfo"),
            uptime_path: PathBuf::from("/proc/uptime"),
            disk_stat_path: PathBuf::from("/"),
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
/// wired in Phase 2 (`ofo-elevate`) or mocked in unit tests.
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

/// Registry of Linux user-session Capability adapters.
pub struct AdapterRegistry {
    executor: ProcessExecutor,
    allowlists: Arc<AllowlistConfig>,
    polkit: Arc<dyn PolkitPowerChecker>,
    elevated: Option<Arc<dyn ElevatedExecutor>>,
    paths: SystemPaths,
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

    pub fn allowlists(&self) -> &AllowlistConfig {
        &self.allowlists
    }

    pub fn is_prerequisite_ready(&self, def: &CapabilityDef) -> bool {
        match def.execution_plane {
            ExecutionPlane::UserSession => true,
            ExecutionPlane::Polkit => self.polkit.is_power_rule_active(),
            ExecutionPlane::ElevatedRunner => {
                self.elevated.as_ref().is_some_and(|e| e.is_available())
            }
        }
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

    /// Builds the Linux Target `pb::CapabilityList` reflecting active prerequisites and allowlists.
    pub fn build_manifest(&self) -> pb::CapabilityList {
        ofo_catalog::build_proto_manifest(
            Platform::Linux,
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
        if !def.supports_platform(Platform::Linux) {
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
        match def.cap_id {
            CapabilityId::DeviceBattery => Ok(self.run_device_battery(&ctx)),
            CapabilityId::DeviceStatus => Ok(self.run_device_status(&ctx)),
            CapabilityId::NetCheck => self.run_net_check(args, timeout, &ctx).await,
            CapabilityId::ServiceStatus => self.run_service_status(args, timeout, &ctx).await,
            CapabilityId::FilesSearch => Ok(self.run_files_search(args, &ctx)?),
            CapabilityId::FilesTrash => self.run_files_trash(args, timeout, &ctx).await,
            CapabilityId::FilesDelete => Ok(self.run_files_delete(args, &ctx)?),
            CapabilityId::AppList => Ok(self.run_app_list(&ctx)),
            CapabilityId::AppLaunch => self.run_app_launch(args, &ctx).await,
            CapabilityId::AppClose => self.run_app_close(args, timeout, &ctx).await,
            CapabilityId::AudioMute => self.run_audio_mute(args, timeout, &ctx).await,
            CapabilityId::AudioVolumeSet => self.run_audio_volume_set(args, timeout, &ctx).await,
            CapabilityId::AudioVolumeStep => self.run_audio_volume_step(args, timeout, &ctx).await,
            CapabilityId::MediaNext => self.run_playerctl("next", timeout, &ctx).await,
            CapabilityId::MediaPause => self.run_playerctl("pause", timeout, &ctx).await,
            CapabilityId::MediaPrevious => self.run_playerctl("previous", timeout, &ctx).await,
            CapabilityId::MediaResume => self.run_playerctl("play", timeout, &ctx).await,
            CapabilityId::DisplayBrightnessSet => {
                self.run_brightness_set(args, timeout, &ctx).await
            }
            CapabilityId::NotifyShow => self.run_notify_show(args, timeout, &ctx).await,
            CapabilityId::SessionLock => self.run_session_lock(timeout, &ctx).await,
            CapabilityId::DeviceRing => self.run_device_ring(args, timeout, &ctx).await,
            CapabilityId::PowerSuspend => self.run_power("suspend", timeout, &ctx).await,
            CapabilityId::PowerRestart => self.run_power("reboot", timeout, &ctx).await,
            CapabilityId::PowerShutdown => self.run_power("poweroff", timeout, &ctx).await,
            CapabilityId::ControlKill | CapabilityId::PkgInstall | CapabilityId::ServiceRestart => {
                Err(AdapterFailure::new(
                    pb::ErrorCode::Denied,
                    "This action cannot run through user-session adapters.",
                ))
            }
        }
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

    fn run_device_battery(&self, ctx: &ExecutionContext<'_>) -> pb::Result {
        let Ok(entries) = std::fs::read_dir(&self.paths.power_supply_dir) else {
            return ok_result(ctx.request_id, vec![arg_bool("has_battery", false)]);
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
            let cap_raw = std::fs::read_to_string(path.join("capacity")).ok();
            let percent = cap_raw
                .and_then(|s| s.trim().parse::<i64>().ok())
                .unwrap_or(-1);
            let status = std::fs::read_to_string(path.join("status"))
                .map(|s| s.trim().to_owned())
                .unwrap_or_else(|_| "Unknown".to_owned());
            let charging = status.eq_ignore_ascii_case("Charging");

            return ok_result(
                ctx.request_id,
                vec![
                    arg_bool("has_battery", true),
                    arg_int("percent", percent),
                    arg_string("status", status),
                    arg_bool("charging", charging),
                ],
            );
        }

        ok_result(ctx.request_id, vec![arg_bool("has_battery", false)])
    }

    fn run_device_status(&self, ctx: &ExecutionContext<'_>) -> pb::Result {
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

    async fn run_net_check(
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
        let connect_fut = tokio::task::spawn_blocking(move || {
            let start = Instant::now();
            let addrs: Vec<_> = match (entry.host.as_str(), entry.port).to_socket_addrs() {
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
                match TcpStream::connect_timeout(&addr, per_addr_timeout) {
                    Ok(_) => {
                        let ms = i64::try_from(start.elapsed().as_millis()).unwrap_or(0);
                        return (true, ms, "connected".to_owned());
                    }
                    Err(err) => {
                        last_err = err.to_string();
                    }
                }
            }
            let ms = i64::try_from(start.elapsed().as_millis()).unwrap_or(0);
            (false, ms, last_err)
        });

        tokio::select! {
            res = tokio::time::timeout(timeout, connect_fut) => {
                match res {
                    Ok(Ok((reachable, latency_ms, detail))) => Ok(ok_result(
                        ctx.request_id,
                        vec![
                            arg_string("check_id", check_id),
                            arg_bool("reachable", reachable),
                            arg_int("latency_ms", latency_ms),
                            arg_string("detail", detail),
                        ],
                    )),
                    Ok(Err(_)) => Ok(status_result(ctx.request_id, pb::Status::Failed)),
                    Err(_) => Ok(status_result(ctx.request_id, pb::Status::TimedOut)),
                }
            }
            _ = wait_cancelled(&mut cancel_rx) => {
                Ok(status_result(ctx.request_id, pb::Status::Cancelled))
            }
        }
    }

    async fn run_service_status(
        &self,
        args: &[pb::Arg],
        timeout: Duration,
        ctx: &ExecutionContext<'_>,
    ) -> Result<pb::Result, AdapterFailure> {
        let service_id = get_str_arg(args, "service_id")?;
        let Some(entry) = self.allowlists.find_service(service_id) else {
            return Err(AdapterFailure::new(
                pb::ErrorCode::InvalidArgs,
                "Unknown service identifier.",
            ));
        };
        if !entry.has_safe_unit_name() {
            return Err(AdapterFailure::new(
                pb::ErrorCode::InvalidArgs,
                "Invalid service unit configuration.",
            ));
        }

        let mut spec = CommandSpec::new("systemctl");
        if entry.user_unit {
            spec = spec.arg("--user");
        }
        spec = spec.args(["status", "--no-pager", "--"]).arg(&entry.unit);

        let outcome = self
            .executor
            .run(&spec, timeout, true, ctx.cancel_rx.clone())
            .await
            .map_err(map_process_err)?;

        match outcome.status {
            ProcessStatus::Exited(code) => {
                let summary = outcome
                    .stdout
                    .lines()
                    .take(4)
                    .collect::<Vec<_>>()
                    .join(" | ");
                let summary = truncate_utf8(&summary, 512).to_owned();
                Ok(ok_result(
                    ctx.request_id,
                    vec![
                        arg_string("service_id", service_id),
                        arg_string("unit", &entry.unit),
                        arg_bool("active", code == 0),
                        arg_int("exit_code", i64::from(code)),
                        arg_string("summary", summary),
                    ],
                ))
            }
            ProcessStatus::TimedOut => Ok(status_result(ctx.request_id, pb::Status::TimedOut)),
            ProcessStatus::Cancelled => Ok(status_result(ctx.request_id, pb::Status::Cancelled)),
        }
    }

    fn run_files_search(
        &self,
        args: &[pb::Arg],
        ctx: &ExecutionContext<'_>,
    ) -> Result<pb::Result, AdapterFailure> {
        let query = get_str_arg(args, "query")?.to_lowercase();
        let folder_id = args.iter().find(|a| a.name == "folder_id").and_then(|a| {
            if let Some(pb::arg::Value::StringValue(s)) = &a.value {
                Some(s.as_str())
            } else {
                None
            }
        });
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

        let mut matches = Vec::new();
        let now_ms = ctx.clock.now_ms();
        let mut store = ctx.file_refs.lock().expect("file_refs mutex poisoned");

        for root in roots {
            let Ok(canon_root) = std::fs::canonicalize(&root) else {
                continue;
            };
            if !canon_root.is_dir() {
                continue;
            }
            let mut queue = VecDeque::new();
            queue.push_back((canon_root.clone(), 0usize));

            while let Some((dir, depth)) = queue.pop_front() {
                if matches.len() >= limit {
                    break;
                }
                let Ok(entries) = std::fs::read_dir(&dir) else {
                    continue;
                };
                for entry in entries.filter_map(Result::ok) {
                    if matches.len() >= limit {
                        break;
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
                    let Ok(file_ref) =
                        store.issue(ctx.controller_node_id, canon_file, identity, now_ms)
                    else {
                        continue;
                    };
                    let modified_unix_ms = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .and_then(|d| i64::try_from(d.as_millis()).ok())
                        .unwrap_or(0);

                    matches.push(pb::FileEntry {
                        file_ref: file_ref.to_vec(),
                        name: name.to_owned(),
                        size: meta.len(),
                        modified_unix_ms,
                    });
                }
            }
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

    async fn run_files_trash(
        &self,
        args: &[pb::Arg],
        timeout: Duration,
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
                    &self.allowlists.trash_dirs,
                )
                .map_err(map_file_ref_err)?
        };

        let path_str = entry.canonical_path.to_string_lossy().into_owned();
        let spec = CommandSpec::new("gio").args(["trash", "--"]).arg(path_str);
        let outcome = self
            .executor
            .run(&spec, timeout, true, ctx.cancel_rx.clone())
            .await
            .map_err(map_process_err)?;
        Ok(map_outcome_to_result(ctx.request_id, outcome))
    }

    fn run_files_delete(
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
            Err(_) => Ok(status_result(ctx.request_id, pb::Status::Failed)),
        }
    }

    fn run_app_list(&self, ctx: &ExecutionContext<'_>) -> pb::Result {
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

    async fn run_app_launch(
        &self,
        args: &[pb::Arg],
        ctx: &ExecutionContext<'_>,
    ) -> Result<pb::Result, AdapterFailure> {
        let app_id = get_str_arg(args, "app_id")?;
        let Some(entry) = self.allowlists.find_app(app_id) else {
            return Err(AdapterFailure::new(
                pb::ErrorCode::InvalidArgs,
                "Unknown application identifier.",
            ));
        };
        let spec = CommandSpec::new(&entry.exec).args(entry.args.iter().cloned());
        let outcome = self
            .executor
            .spawn_check(&spec, Duration::from_millis(200), ctx.cancel_rx.clone())
            .await
            .map_err(map_process_err)?;
        Ok(map_outcome_to_result(ctx.request_id, outcome))
    }

    async fn run_app_close(
        &self,
        args: &[pb::Arg],
        timeout: Duration,
        ctx: &ExecutionContext<'_>,
    ) -> Result<pb::Result, AdapterFailure> {
        let app_id = get_str_arg(args, "app_id")?;
        let Some(entry) = self.allowlists.find_app(app_id) else {
            return Err(AdapterFailure::new(
                pb::ErrorCode::InvalidArgs,
                "Unknown application identifier.",
            ));
        };
        let proc_name = entry
            .process_name
            .as_deref()
            .unwrap_or_else(|| {
                Path::new(&entry.exec)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(entry.exec.as_str())
            })
            .to_owned();

        let spec = CommandSpec::new("pkill").args(["-TERM", "-x", "--", &proc_name]);
        let outcome = self
            .executor
            .run(&spec, timeout, true, ctx.cancel_rx.clone())
            .await
            .map_err(map_process_err)?;

        match outcome.status {
            ProcessStatus::Exited(0) => {
                Ok(ok_result(ctx.request_id, vec![arg_bool("closed", true)]))
            }
            ProcessStatus::Exited(1) => {
                Ok(ok_result(ctx.request_id, vec![arg_bool("closed", false)]))
            }
            ProcessStatus::Exited(_) => Ok(status_result(ctx.request_id, pb::Status::Failed)),
            ProcessStatus::TimedOut => Ok(status_result(ctx.request_id, pb::Status::TimedOut)),
            ProcessStatus::Cancelled => Ok(status_result(ctx.request_id, pb::Status::Cancelled)),
        }
    }

    async fn run_audio_mute(
        &self,
        args: &[pb::Arg],
        timeout: Duration,
        ctx: &ExecutionContext<'_>,
    ) -> Result<pb::Result, AdapterFailure> {
        let muted = get_bool_arg(args, "muted")?;
        let val = if muted { "1" } else { "0" };
        let wpctl = CommandSpec::new("wpctl").args(["set-mute", "@DEFAULT_AUDIO_SINK@", val]);
        let pactl = CommandSpec::new("pactl").args(["set-sink-mute", "@DEFAULT_SINK@", val]);
        self.run_with_fallback(&wpctl, &pactl, timeout, ctx).await
    }

    async fn run_audio_volume_set(
        &self,
        args: &[pb::Arg],
        timeout: Duration,
        ctx: &ExecutionContext<'_>,
    ) -> Result<pb::Result, AdapterFailure> {
        let percent = get_int_arg(args, "percent")?.clamp(0, 100);
        let pct_arg = format!("{percent}%");
        let wpctl =
            CommandSpec::new("wpctl").args(["set-volume", "@DEFAULT_AUDIO_SINK@", &pct_arg]);
        let pactl = CommandSpec::new("pactl").args(["set-sink-volume", "@DEFAULT_SINK@", &pct_arg]);
        self.run_with_fallback(&wpctl, &pactl, timeout, ctx).await
    }

    async fn run_audio_volume_step(
        &self,
        args: &[pb::Arg],
        timeout: Duration,
        ctx: &ExecutionContext<'_>,
    ) -> Result<pb::Result, AdapterFailure> {
        let delta = get_int_arg(args, "delta")?.clamp(-100, 100);
        if delta == 0 {
            return Ok(status_result(ctx.request_id, pb::Status::Ok));
        }
        let wpctl_arg = if delta > 0 {
            format!("{delta}%+")
        } else {
            format!("{}%-", delta.abs())
        };
        let pactl_arg = if delta > 0 {
            format!("+{delta}%")
        } else {
            format!("{delta}%")
        };
        let wpctl = CommandSpec::new("wpctl").args([
            "set-volume",
            "-l",
            "1.0",
            "@DEFAULT_AUDIO_SINK@",
            &wpctl_arg,
        ]);
        let pactl =
            CommandSpec::new("pactl").args(["set-sink-volume", "@DEFAULT_SINK@", &pactl_arg]);
        self.run_with_fallback(&wpctl, &pactl, timeout, ctx).await
    }

    async fn run_with_fallback(
        &self,
        primary: &CommandSpec,
        fallback: &CommandSpec,
        timeout: Duration,
        ctx: &ExecutionContext<'_>,
    ) -> Result<pb::Result, AdapterFailure> {
        match self
            .executor
            .run(primary, timeout, true, ctx.cancel_rx.clone())
            .await
        {
            Ok(outcome) => Ok(map_outcome_to_result(ctx.request_id, outcome)),
            Err(ProcessError::Spawn { source, .. })
                if source.kind() == std::io::ErrorKind::NotFound =>
            {
                let outcome = self
                    .executor
                    .run(fallback, timeout, true, ctx.cancel_rx.clone())
                    .await
                    .map_err(map_process_err)?;
                Ok(map_outcome_to_result(ctx.request_id, outcome))
            }
            Err(err) => Err(map_process_err(err)),
        }
    }

    async fn run_playerctl(
        &self,
        subcmd: &str,
        timeout: Duration,
        ctx: &ExecutionContext<'_>,
    ) -> Result<pb::Result, AdapterFailure> {
        let spec = CommandSpec::new("playerctl").arg(subcmd);
        let outcome = self
            .executor
            .run(&spec, timeout, true, ctx.cancel_rx.clone())
            .await
            .map_err(map_process_err)?;
        Ok(map_outcome_to_result(ctx.request_id, outcome))
    }

    async fn run_brightness_set(
        &self,
        args: &[pb::Arg],
        timeout: Duration,
        ctx: &ExecutionContext<'_>,
    ) -> Result<pb::Result, AdapterFailure> {
        let percent = get_int_arg(args, "percent")?.clamp(1, 100);
        let spec = CommandSpec::new("brightnessctl").args(["set", &format!("{percent}%")]);
        let outcome = self
            .executor
            .run(&spec, timeout, true, ctx.cancel_rx.clone())
            .await
            .map_err(map_process_err)?;
        Ok(map_outcome_to_result(ctx.request_id, outcome))
    }

    async fn run_notify_show(
        &self,
        args: &[pb::Arg],
        timeout: Duration,
        ctx: &ExecutionContext<'_>,
    ) -> Result<pb::Result, AdapterFailure> {
        let raw_text = get_str_arg(args, "text")?;
        // Treat notification text strictly as inert data: strip control characters and pass after `--`.
        let sanitized: String = raw_text
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        let spec =
            CommandSpec::new("notify-send").args(["--app-name=Ofo", "--", "Ofo", sanitized.trim()]);
        let outcome = self
            .executor
            .run(&spec, timeout, true, ctx.cancel_rx.clone())
            .await
            .map_err(map_process_err)?;
        Ok(map_outcome_to_result(ctx.request_id, outcome))
    }

    async fn run_session_lock(
        &self,
        timeout: Duration,
        ctx: &ExecutionContext<'_>,
    ) -> Result<pb::Result, AdapterFailure> {
        let spec = CommandSpec::new("loginctl").arg("lock-session");
        let outcome = self
            .executor
            .run(&spec, timeout, true, ctx.cancel_rx.clone())
            .await
            .map_err(map_process_err)?;
        Ok(map_outcome_to_result(ctx.request_id, outcome))
    }

    async fn run_device_ring(
        &self,
        args: &[pb::Arg],
        timeout: Duration,
        ctx: &ExecutionContext<'_>,
    ) -> Result<pb::Result, AdapterFailure> {
        let seconds = get_int_arg(args, "seconds")?.clamp(1, 60);
        let ring_timeout = timeout.min(Duration::from_secs(seconds as u64));
        let spec =
            CommandSpec::new("canberra-gtk-play").args(["--id=phone-incoming-call", "--loop=60"]);
        let outcome = self
            .executor
            .run(&spec, ring_timeout, true, ctx.cancel_rx.clone())
            .await
            .map_err(map_process_err)?;
        Ok(map_outcome_to_result(ctx.request_id, outcome))
    }

    async fn run_power(
        &self,
        verb: &str,
        timeout: Duration,
        ctx: &ExecutionContext<'_>,
    ) -> Result<pb::Result, AdapterFailure> {
        if !self.polkit.is_power_rule_active() {
            return Err(AdapterFailure::new(
                pb::ErrorCode::Denied,
                "Power control is disabled because the local polkit rule is not active.",
            ));
        }
        let spec = CommandSpec::new("systemctl").arg(verb);
        let outcome = self
            .executor
            .run(&spec, timeout, true, ctx.cancel_rx.clone())
            .await
            .map_err(map_process_err)?;
        Ok(map_outcome_to_result(ctx.request_id, outcome))
    }
}

fn ok_result(request_id: &[u8], values: Vec<pb::Arg>) -> pb::Result {
    pb::Result {
        request_id: request_id.to_vec(),
        status: pb::Status::Ok as i32,
        values,
        files: Vec::new(),
        items: Vec::new(),
        pending_request_ids: Vec::new(),
    }
}

fn status_result(request_id: &[u8], status: pb::Status) -> pb::Result {
    pb::Result {
        request_id: request_id.to_vec(),
        status: status as i32,
        values: Vec::new(),
        files: Vec::new(),
        items: Vec::new(),
        pending_request_ids: Vec::new(),
    }
}

fn map_outcome_to_result(request_id: &[u8], outcome: ProcessOutcome) -> pb::Result {
    let status = match outcome.status {
        ProcessStatus::Exited(0) => pb::Status::Ok,
        ProcessStatus::Exited(_) => pb::Status::Failed,
        ProcessStatus::TimedOut => pb::Status::TimedOut,
        ProcessStatus::Cancelled => pb::Status::Cancelled,
    };
    status_result(request_id, status)
}

fn map_process_err(err: ProcessError) -> AdapterFailure {
    AdapterFailure::new(
        pb::ErrorCode::Denied,
        format!("Action could not run on this target: {err}"),
    )
}

fn map_file_ref_err(err: FileRefError) -> AdapterFailure {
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

fn extract_file_ref(args: &[pb::Arg]) -> Result<[u8; 16], AdapterFailure> {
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

fn get_str_arg<'a>(args: &'a [pb::Arg], name: &str) -> Result<&'a str, AdapterFailure> {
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

fn get_int_arg(args: &[pb::Arg], name: &str) -> Result<i64, AdapterFailure> {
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

fn get_bool_arg(args: &[pb::Arg], name: &str) -> Result<bool, AdapterFailure> {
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

fn arg_string(name: &str, val: impl Into<String>) -> pb::Arg {
    pb::Arg {
        name: name.to_owned(),
        value: Some(pb::arg::Value::StringValue(val.into())),
    }
}

fn arg_int(name: &str, val: i64) -> pb::Arg {
    pb::Arg {
        name: name.to_owned(),
        value: Some(pb::arg::Value::IntValue(val)),
    }
}

fn arg_bool(name: &str, val: bool) -> pb::Arg {
    pb::Arg {
        name: name.to_owned(),
        value: Some(pb::arg::Value::BoolValue(val)),
    }
}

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

fn parse_kb_value(rest: &str) -> i64 {
    rest.split_whitespace()
        .next()
        .and_then(|num| num.parse::<i64>().ok())
        .unwrap_or(0)
}

fn parse_uptime_seconds(path: &Path) -> i64 {
    let Ok(contents) = std::fs::read_to_string(path) else {
        return 0;
    };
    contents
        .split_whitespace()
        .next()
        .and_then(|s| s.parse::<f64>().ok())
        .map(|secs| secs as i64)
        .unwrap_or(0)
}

fn read_disk_stats(path: &Path) -> (i64, i64) {
    #[cfg(unix)]
    {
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
    #[cfg(not(unix))]
    {
        let _ = path;
        (0, 0)
    }
}

fn truncate_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut idx = max_bytes;
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    &s[..idx]
}

async fn wait_cancelled(cancel_rx: &mut watch::Receiver<bool>) {
    while !*cancel_rx.borrow() {
        if cancel_rx.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}
