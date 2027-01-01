//! Linux user-session Capability adapters (desktop-specific backends).
//!
//! Pure-Rust and Linux-kernel (`/sys`, `/proc`, `statvfs`) capabilities shared with Android
//! live in `super` (`adapters/mod.rs`).

use std::path::Path;
use std::time::Duration;

use ofo_catalog::{CapabilityDef, CapabilityId};
use ofo_proto::pb;

use super::{
    AdapterFailure, AdapterRegistry, ExecutionContext, arg_bool, arg_int, arg_string,
    extract_file_ref, get_bool_arg, get_int_arg, get_str_arg, map_file_ref_err,
    map_outcome_to_result, map_process_err, ok_result, status_result, truncate_utf8,
};
use crate::process::{CommandSpec, ProcessError, ProcessOutcome, ProcessStatus};

/// Capabilities implemented by the Linux adapter (plus `ElevatedRunner` capabilities routed
/// through `ofo-elevate`). `control.kill` is handled universally in `TargetEngine`.
pub(crate) const fn is_implemented(cap_id: CapabilityId) -> bool {
    let _ = cap_id;
    true
}

pub(crate) async fn execute_platform_step(
    registry: &AdapterRegistry,
    def: &'static CapabilityDef,
    args: &[pb::Arg],
    timeout: Duration,
    ctx: ExecutionContext<'_>,
) -> Result<pb::Result, AdapterFailure> {
    match def.cap_id {
        CapabilityId::DeviceBattery => registry.run_device_battery(&ctx),
        CapabilityId::DeviceStatus => Ok(registry.run_device_status(&ctx)),
        CapabilityId::NetCheck => registry.run_net_check(args, timeout, &ctx).await,
        CapabilityId::ServiceStatus => registry.run_service_status(args, timeout, &ctx).await,
        CapabilityId::FilesSearch => registry.run_files_search(args, &ctx),
        CapabilityId::FilesTrash => registry.run_files_trash(args, timeout, &ctx).await,
        CapabilityId::FilesDelete => registry.run_files_delete(args, &ctx),
        CapabilityId::AppList => Ok(registry.run_app_list(&ctx)),
        CapabilityId::AppLaunch => registry.run_app_launch(args, &ctx).await,
        CapabilityId::AppClose => registry.run_app_close(args, timeout, &ctx).await,
        CapabilityId::AudioMute => registry.run_audio_mute(args, timeout, &ctx).await,
        CapabilityId::AudioVolumeSet => registry.run_audio_volume_set(args, timeout, &ctx).await,
        CapabilityId::AudioVolumeStep => registry.run_audio_volume_step(args, timeout, &ctx).await,
        CapabilityId::MediaNext => registry.run_media_mpris("next", timeout, &ctx).await,
        CapabilityId::MediaPause => registry.run_media_mpris("pause", timeout, &ctx).await,
        CapabilityId::MediaPrevious => registry.run_media_mpris("previous", timeout, &ctx).await,
        CapabilityId::MediaResume => registry.run_media_mpris("play", timeout, &ctx).await,
        CapabilityId::DisplayBrightnessSet => {
            registry.run_brightness_set(args, timeout, &ctx).await
        }
        CapabilityId::NotifyShow => registry.run_notify_show(args, timeout, &ctx).await,
        CapabilityId::SessionLock => registry.run_session_lock(timeout, &ctx).await,
        CapabilityId::DeviceRing => registry.run_device_ring(args, timeout, &ctx).await,
        CapabilityId::PowerSuspend => registry.run_power("suspend", timeout, &ctx).await,
        CapabilityId::PowerRestart => registry.run_power("reboot", timeout, &ctx).await,
        CapabilityId::PowerShutdown => registry.run_power("poweroff", timeout, &ctx).await,
        CapabilityId::ControlKill | CapabilityId::PkgInstall | CapabilityId::ServiceRestart => {
            Err(AdapterFailure::new(
                pb::ErrorCode::Denied,
                "This action cannot run through user-session adapters.",
            ))
        }
    }
}

impl AdapterRegistry {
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
                let raw_summary = if !outcome.stdout.trim().is_empty() {
                    &outcome.stdout
                } else {
                    &outcome.stderr
                };
                let summary = raw_summary.lines().take(4).collect::<Vec<_>>().join(" | ");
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

        // Re-verify identity immediately before handing off to external `gio trash`.
        // (Residual TOCTOU exists out-of-process because `gio` resolves paths itself.)
        let current =
            crate::stores::FileIdentity::from_regular_file_no_follow(&entry.canonical_path)
                .map_err(map_file_ref_err)?;
        if current != entry.identity {
            return Err(AdapterFailure::new(
                pb::ErrorCode::Denied,
                "Target file changed before moving to trash.",
            ));
        }

        let path_str = entry.canonical_path.to_string_lossy().into_owned();
        let spec = CommandSpec::new("gio").args(["trash", "--"]).arg(path_str);
        let outcome = self
            .executor
            .run(&spec, timeout, true, ctx.cancel_rx.clone())
            .await
            .map_err(map_process_err)?;
        Ok(map_outcome_to_result(ctx.request_id, outcome))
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
        _timeout: Duration,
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
            .trim()
            .to_owned();
        if proc_name.is_empty() || proc_name.chars().any(char::is_control) {
            return Err(AdapterFailure::new(
                pb::ErrorCode::InvalidArgs,
                "Invalid application process name configuration.",
            ));
        }

        // Match only processes owned by our EUID via `/proc/<pid>/exe` (or `comm` fallback)
        // to avoid Linux `pkill -x` 15-byte `comm` truncation and cross-user matches.
        if *ctx.cancel_rx.borrow() {
            return Ok(status_result(ctx.request_id, pb::Status::Cancelled));
        }
        let cancel_rx = ctx.cancel_rx.clone();
        let closed = match tokio::task::spawn_blocking(move || {
            let my_uid = rustix::process::geteuid().as_raw();
            let my_pid = std::process::id();
            let mut closed = false;
            if let Ok(entries) = std::fs::read_dir("/proc") {
                for ent in entries.filter_map(Result::ok) {
                    if *cancel_rx.borrow() {
                        break;
                    }
                    let Ok(pid_num) = ent.file_name().to_string_lossy().parse::<u32>() else {
                        continue;
                    };
                    if pid_num == my_pid {
                        continue;
                    }
                    let proc_dir = ent.path();
                    let Ok(status_text) = std::fs::read_to_string(proc_dir.join("status")) else {
                        continue;
                    };
                    let uid_match = status_text.lines().any(|line| {
                        line.strip_prefix("Uid:")
                            .and_then(|rest| rest.split_whitespace().nth(1))
                            .and_then(|u| u.parse::<u32>().ok())
                            == Some(my_uid)
                    });
                    if !uid_match {
                        continue;
                    }
                    let name_match = std::fs::read_link(proc_dir.join("exe"))
                        .ok()
                        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                        .map(|exe_name| exe_name == proc_name)
                        .unwrap_or_else(|| {
                            std::fs::read_to_string(proc_dir.join("comm"))
                                .map(|c| c.trim() == proc_name)
                                .unwrap_or(false)
                        });
                    if name_match
                        && let Ok(pid_i32) = i32::try_from(pid_num)
                        && let Some(pid) = rustix::process::Pid::from_raw(pid_i32)
                        && rustix::process::kill_process(pid, rustix::process::Signal::TERM).is_ok()
                    {
                        closed = true;
                    }
                }
            }
            closed
        })
        .await
        {
            Ok(closed) => closed,
            Err(_) => return Ok(status_result(ctx.request_id, pb::Status::Failed)),
        };
        Ok(ok_result(ctx.request_id, vec![arg_bool("closed", closed)]))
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
        let deadline = tokio::time::Instant::now() + timeout;
        match self
            .executor
            .run(primary, timeout, true, ctx.cancel_rx.clone())
            .await
        {
            Ok(outcome) if matches!(outcome.status, ProcessStatus::Exited(0)) => {
                Ok(map_outcome_to_result(ctx.request_id, outcome))
            }
            Ok(outcome)
                if matches!(
                    outcome.status,
                    ProcessStatus::TimedOut | ProcessStatus::Cancelled
                ) =>
            {
                Ok(map_outcome_to_result(ctx.request_id, outcome))
            }
            Ok(_) => {
                let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                if remaining.is_zero() {
                    return Ok(map_outcome_to_result(
                        ctx.request_id,
                        ProcessOutcome {
                            status: ProcessStatus::TimedOut,
                            stdout: String::new(),
                            stderr: String::new(),
                        },
                    ));
                }
                let outcome = self
                    .executor
                    .run(fallback, remaining, true, ctx.cancel_rx.clone())
                    .await
                    .map_err(map_process_err)?;
                Ok(map_outcome_to_result(ctx.request_id, outcome))
            }
            Err(ProcessError::Spawn { source, .. })
                if source.kind() == std::io::ErrorKind::NotFound =>
            {
                let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                if remaining.is_zero() {
                    return Ok(map_outcome_to_result(
                        ctx.request_id,
                        ProcessOutcome {
                            status: ProcessStatus::TimedOut,
                            stdout: String::new(),
                            stderr: String::new(),
                        },
                    ));
                }
                let outcome = self
                    .executor
                    .run(fallback, remaining, true, ctx.cancel_rx.clone())
                    .await
                    .map_err(map_process_err)?;
                Ok(map_outcome_to_result(ctx.request_id, outcome))
            }
            Err(err) => Err(map_process_err(err)),
        }
    }

    async fn run_media_mpris(
        &self,
        subcmd: &str,
        timeout: Duration,
        ctx: &ExecutionContext<'_>,
    ) -> Result<pb::Result, AdapterFailure> {
        let mut cancel_rx = ctx.cancel_rx.clone();
        let mpris_res = tokio::select! {
            _ = cancel_rx.changed() => {
                return Ok(status_result(ctx.request_id, pb::Status::Cancelled));
            }
            res = tokio::time::timeout(timeout, call_mpris_player(subcmd)) => res,
        };
        match mpris_res {
            Ok(Ok(())) => Ok(status_result(ctx.request_id, pb::Status::Ok)),
            Ok(Err(MprisError::NoMediaLoaded)) => Err(AdapterFailure::new(
                pb::ErrorCode::Denied,
                "No active media track is loaded to play.",
            )),
            // Fall back to `playerctl` only when D-Bus/MPRIS is unavailable or has no players.
            Ok(Err(MprisError::Unavailable)) => self.run_playerctl(subcmd, timeout, ctx).await,
            Ok(Err(MprisError::Failed(msg))) => {
                Err(AdapterFailure::new(pb::ErrorCode::Denied, msg))
            }
            Err(_) => Ok(status_result(ctx.request_id, pb::Status::TimedOut)),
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
        if subcmd == "play" && matches!(outcome.status, ProcessStatus::Exited(0)) {
            // Confirm playback actually started; players open with no media loaded exit 0 without playing.
            let status_spec = CommandSpec::new("playerctl").arg("status");
            if let Ok(status_out) = self
                .executor
                .run(
                    &status_spec,
                    Duration::from_secs(2),
                    true,
                    ctx.cancel_rx.clone(),
                )
                .await
            {
                let state = status_out.stdout.trim();
                if !state.eq_ignore_ascii_case("Playing") {
                    return Err(AdapterFailure::new(
                        pb::ErrorCode::Denied,
                        "No active media track is loaded to play.",
                    ));
                }
            }
        }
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
        // Treat notification text strictly as inert data: strip control chars, escape markup,
        // and pass after `--`.
        let sanitized: String = raw_text
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        let escaped = sanitized
            .trim()
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let spec = CommandSpec::new("notify-send").args(["--app-name=Ọfọ", "--", "Ọfọ", &escaped]);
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
        _timeout: Duration,
        ctx: &ExecutionContext<'_>,
    ) -> Result<pb::Result, AdapterFailure> {
        let raw_seconds = get_int_arg(args, ofo_catalog::constants::DEVICE_RING_ARG_SECONDS)?;
        let play_once = raw_seconds == ofo_catalog::constants::DEVICE_RING_FINISH_SENTINEL;
        let ring_timeout = Duration::from_secs(if play_once {
            ofo_catalog::constants::DEVICE_RING_MAX_SECS as u64
        } else {
            raw_seconds.clamp(
                ofo_catalog::constants::DEVICE_RING_MIN_SECS,
                ofo_catalog::constants::DEVICE_RING_MAX_SECS,
            ) as u64
        });

        // 1. Desktop sound theme via libcanberra (`phone-incoming-call`).
        // `--loop=60` is 60 repeats (not seconds), intentionally bounded here because
        // `ProcessExecutor` terminates the process tree after `ring_timeout` (1..=60 s),
        // on `cancel`, or on Tier 9 `control.kill`. In `"ring finish"` mode (`play_once`),
        // omit `--loop` so the sound file plays once to completion.
        let mut canberra = CommandSpec::new("canberra-gtk-play").arg("--id=phone-incoming-call");
        if !play_once {
            canberra = canberra.arg("--loop=60");
        }
        let canberra_outcome = self
            .executor
            .run(&canberra, ring_timeout, true, ctx.cancel_rx.clone())
            .await;
        match canberra_outcome {
            // `canberra-gtk-play --loop=60` runs until `ring_timeout` expires, so TimedOut is normal completion.
            Ok(outcome) if matches!(outcome.status, ProcessStatus::TimedOut) => {
                return Ok(status_result(ctx.request_id, pb::Status::Ok));
            }
            Ok(outcome) => return Ok(map_outcome_to_result(ctx.request_id, outcome)),
            Err(ProcessError::Spawn { source, .. })
                if source.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(map_process_err(err)),
        }

        // 2. PipeWire / PulseAudio playing the freedesktop sound file directly (no GTK required).
        const RING_OGA: &str = "/usr/share/sounds/freedesktop/stereo/phone-incoming-call.oga";
        if Path::new(RING_OGA).is_file() {
            let deadline = tokio::time::Instant::now() + ring_timeout;
            for tool in ["pw-play", "paplay"] {
                let mut used = false;
                loop {
                    let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                    if remaining.is_zero() {
                        return Ok(status_result(ctx.request_id, pb::Status::Ok));
                    }
                    let spec = CommandSpec::new(tool).arg(RING_OGA);
                    match self
                        .executor
                        .run(&spec, remaining, true, ctx.cancel_rx.clone())
                        .await
                    {
                        Ok(outcome) if matches!(outcome.status, ProcessStatus::TimedOut) => {
                            return Ok(status_result(ctx.request_id, pb::Status::Ok));
                        }
                        Ok(outcome) if matches!(outcome.status, ProcessStatus::Cancelled) => {
                            return Ok(map_outcome_to_result(ctx.request_id, outcome));
                        }
                        Ok(outcome) if matches!(outcome.status, ProcessStatus::Exited(0)) => {
                            if play_once {
                                return Ok(status_result(ctx.request_id, pb::Status::Ok));
                            }
                            used = true;
                            let mut cancel_rx = ctx.cancel_rx.clone();
                            tokio::select! {
                                _ = tokio::time::sleep(Duration::from_millis(800)) => continue,
                                _ = cancel_rx.changed() => {
                                    return Ok(status_result(ctx.request_id, pb::Status::Cancelled));
                                }
                            }
                        }
                        Ok(outcome) => {
                            if used {
                                return Ok(map_outcome_to_result(ctx.request_id, outcome));
                            }
                            break;
                        }
                        Err(ProcessError::Spawn { source, .. })
                            if source.kind() == std::io::ErrorKind::NotFound =>
                        {
                            break;
                        }
                        Err(err) => return Err(map_process_err(err)),
                    }
                }
            }
        }

        // 3. Direct pure-Rust dual-tone phone ring via `DeviceRingHook` (`cpal`) when available.
        if self.ring_hook.is_some()
            && let Ok(res) = self.run_device_ring_via_hook(args, ctx).await
        {
            return Ok(res);
        }

        // 4. Headless ALSA fallback: warm 440 Hz A4 sine wave (easier on the ears than 1 kHz).
        // `-l 0` loops indefinitely until `ProcessExecutor` kills the process tree at
        // `speaker_timeout` (1..=60 s), on `cancel`, or on Tier 9 `control.kill`.
        // Synthesized audio ignores `"ring finish"` and uses `DEVICE_RING_DEFAULT_SECS`.
        let speaker_timeout = if play_once {
            Duration::from_secs(ofo_catalog::constants::DEVICE_RING_DEFAULT_SECS as u64)
        } else {
            ring_timeout
        };
        let speaker = CommandSpec::new("speaker-test")
            .args(["-t", "sine", "-f", "440", "-c", "1", "-l", "0"]);
        let outcome = self
            .executor
            .run(&speaker, speaker_timeout, true, ctx.cancel_rx.clone())
            .await
            .map_err(map_process_err)?;
        match outcome.status {
            ProcessStatus::TimedOut => Ok(status_result(ctx.request_id, pb::Status::Ok)),
            _ => Ok(map_outcome_to_result(ctx.request_id, outcome)),
        }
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

enum MprisError {
    Unavailable,
    NoMediaLoaded,
    Failed(String),
}

async fn mpris_get_playback_status(conn: &zbus::Connection, bus_name: &str) -> Option<String> {
    let reply = conn
        .call_method(
            Some(bus_name),
            "/org/mpris/MediaPlayer2",
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &("org.mpris.MediaPlayer2.Player", "PlaybackStatus"),
        )
        .await
        .ok()?;
    let val: zbus::zvariant::OwnedValue = reply.body().deserialize().ok()?;
    val.try_into().ok()
}

async fn call_mpris_player(subcmd: &str) -> Result<(), MprisError> {
    let method = match subcmd {
        "play" => "Play",
        "pause" => "Pause",
        "next" => "Next",
        "previous" => "Previous",
        _ => {
            return Err(MprisError::Failed(format!(
                "Unsupported media command: {subcmd}"
            )));
        }
    };
    let conn = zbus::Connection::session()
        .await
        .map_err(|_| MprisError::Unavailable)?;
    let list_reply = conn
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "ListNames",
            &(),
        )
        .await
        .map_err(|_| MprisError::Unavailable)?;
    let names: Vec<String> = list_reply
        .body()
        .deserialize()
        .map_err(|_| MprisError::Unavailable)?;
    let players: Vec<String> = names
        .into_iter()
        .filter(|n| n.starts_with("org.mpris.MediaPlayer2."))
        .collect();
    if players.is_empty() {
        return Err(MprisError::Unavailable);
    }

    let preferred_status = match subcmd {
        "play" => "Paused",
        _ => "Playing",
    };
    let mut chosen: Option<String> = None;
    for name in &players {
        if let Some(status) = mpris_get_playback_status(&conn, name).await
            && status.eq_ignore_ascii_case(preferred_status)
        {
            chosen = Some(name.clone());
            break;
        }
    }
    let target = chosen.unwrap_or_else(|| players[0].clone());

    conn.call_method(
        Some(target.as_str()),
        "/org/mpris/MediaPlayer2",
        Some("org.mpris.MediaPlayer2.Player"),
        method,
        &(),
    )
    .await
    .map_err(|err| MprisError::Failed(format!("MPRIS {method} failed: {err}")))?;

    if subcmd == "play" {
        let status = mpris_get_playback_status(&conn, &target)
            .await
            .unwrap_or_default();
        if !status.eq_ignore_ascii_case("Playing") {
            return Err(MprisError::NoMediaLoaded);
        }
    }
    Ok(())
}
