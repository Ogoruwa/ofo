//! Process-tree executor using `systemd --user` transient scopes with `rustix` `setpgid` fallback.

use std::process::Stdio;
use std::time::Duration;

use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use tokio::sync::watch;

use crate::stores::random_16;

const MAX_CAPTURED_BYTES: usize = 64 * 1024;
#[cfg(target_os = "linux")]
const SYSTEMD_PROBE_TIMEOUT: Duration = Duration::from_millis(500);
const SYSTEMD_REAP_TIMEOUT: Duration = Duration::from_secs(2);
const PIPE_DRAIN_TIMEOUT: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessBackend {
    /// Automatically choose `systemd --user` transient scope when active, else `setpgid` fallback.
    Auto,
    /// Force `systemd-run --user --scope` (cgroup v2 containment).
    SystemdScope,
    /// Force `rustix::process::setpgid` + `kill_process_group` containment.
    ProcessGroupFallback,
}

#[derive(Debug, Clone)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

impl CommandSpec {
    pub fn new(program: impl Into<String>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            env: Vec::new(),
        }
    }

    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    pub fn env(mut self, key: impl Into<String>, val: impl Into<String>) -> Self {
        self.env.push((key.into(), val.into()));
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessStatus {
    Exited(i32),
    TimedOut,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessOutcome {
    pub status: ProcessStatus,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Debug, Error)]
pub enum ProcessError {
    #[error("failed to spawn process `{program}`: {source}")]
    Spawn {
        program: String,
        #[source]
        source: std::io::Error,
    },
    #[error("process I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Executes external commands inside an isolated process tree (cgroup v2 scope or process group).
#[derive(Debug, Clone)]
pub struct ProcessExecutor {
    backend: ProcessBackend,
}

impl Default for ProcessExecutor {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcessExecutor {
    pub fn new() -> Self {
        Self {
            backend: ProcessBackend::Auto,
        }
    }

    pub fn with_backend(backend: ProcessBackend) -> Self {
        Self { backend }
    }

    /// Probes whether `systemd --user` is active and able to create transient scopes.
    pub fn is_systemd_user_available() -> bool {
        #[cfg(target_os = "linux")]
        {
            if std::env::var_os("XDG_RUNTIME_DIR").is_none()
                && std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none()
            {
                return false;
            }
            let Ok(output) = std::process::Command::new("systemctl")
                .args(["--user", "is-system-running"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .output()
            else {
                return false;
            };
            let state = String::from_utf8_lossy(&output.stdout);
            let trimmed = state.trim();
            output.status.success() || trimmed == "running" || trimmed == "degraded"
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }

    /// Async probe for whether `systemd --user` is active, bounded by [`SYSTEMD_PROBE_TIMEOUT`].
    async fn is_systemd_user_available_async() -> bool {
        #[cfg(target_os = "linux")]
        {
            if std::env::var_os("XDG_RUNTIME_DIR").is_none()
                && std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none()
            {
                return false;
            }
            let fut = Command::new("systemctl")
                .args(["--user", "is-system-running"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .output();
            let Ok(Ok(output)) = tokio::time::timeout(SYSTEMD_PROBE_TIMEOUT, fut).await else {
                return false;
            };
            let state = String::from_utf8_lossy(&output.stdout);
            let trimmed = state.trim();
            output.status.success() || trimmed == "running" || trimmed == "degraded"
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }

    async fn effective_backend_async(&self) -> ProcessBackend {
        match self.backend {
            ProcessBackend::Auto => {
                if Self::is_systemd_user_available_async().await {
                    ProcessBackend::SystemdScope
                } else {
                    ProcessBackend::ProcessGroupFallback
                }
            }
            other => other,
        }
    }

    /// Runs `spec` with timeout and cancellation support, reaping the full process tree on abort.
    pub async fn run(
        &self,
        spec: &CommandSpec,
        timeout: Duration,
        interruptible: bool,
        mut cancel_rx: watch::Receiver<bool>,
    ) -> Result<ProcessOutcome, ProcessError> {
        let backend = self.effective_backend_async().await;
        match backend {
            ProcessBackend::SystemdScope => {
                self.run_systemd_scope(spec, timeout, interruptible, &mut cancel_rx)
                    .await
            }
            ProcessBackend::ProcessGroupFallback | ProcessBackend::Auto => {
                self.run_pgid(spec, timeout, interruptible, &mut cancel_rx)
                    .await
            }
        }
    }

    /// Spawns `spec` without waiting for long-lived GUI processes to exit (for `app.launch`),
    /// checking briefly (`grace`) that it did not fail immediately.
    pub async fn spawn_check(
        &self,
        spec: &CommandSpec,
        grace: Duration,
        mut cancel_rx: watch::Receiver<bool>,
    ) -> Result<ProcessOutcome, ProcessError> {
        if *cancel_rx.borrow() {
            return Ok(ProcessOutcome {
                status: ProcessStatus::Cancelled,
                stdout: String::new(),
                stderr: String::new(),
            });
        }

        let mut cmd = build_base_command(spec);
        #[cfg(unix)]
        configure_new_pgid(&mut cmd);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = cmd.spawn().map_err(|source| ProcessError::Spawn {
            program: spec.program.clone(),
            source,
        })?;

        let raw_pid = child.id();
        let stdout_task = spawn_pipe_reader(child.stdout.take());
        let stderr_task = spawn_pipe_reader(child.stderr.take());

        let (status, left_running) = tokio::select! {
            wait_res = child.wait() => {
                let exit = wait_res?;
                (ProcessStatus::Exited(exit.code().unwrap_or(-1)), false)
            }
            _ = tokio::time::sleep(grace) => {
                // Process stayed alive past initial launch grace period; leave running.
                drop(child);
                (ProcessStatus::Exited(0), true)
            }
            _ = wait_for_cancel(&mut cancel_rx) => {
                reap_pgid(raw_pid, &mut child).await;
                (ProcessStatus::Cancelled, false)
            }
        };

        let (stdout, stderr) = if left_running {
            // Do not wait for EOF on stdio kept open by a detached GUI app.
            if let Some(t) = stdout_task {
                t.abort();
            }
            if let Some(t) = stderr_task {
                t.abort();
            }
            (String::new(), String::new())
        } else {
            (
                finish_reader(stdout_task).await,
                finish_reader(stderr_task).await,
            )
        };
        Ok(ProcessOutcome {
            status,
            stdout,
            stderr,
        })
    }

    async fn run_systemd_scope(
        &self,
        spec: &CommandSpec,
        timeout: Duration,
        interruptible: bool,
        cancel_rx: &mut watch::Receiver<bool>,
    ) -> Result<ProcessOutcome, ProcessError> {
        let suffix = random_16()
            .map(|b| b.iter().map(|x| format!("{x:02x}")).collect::<String>())
            .map_err(|_| ProcessError::Spawn {
                program: "systemd-run".into(),
                source: std::io::Error::other("OS CSPRNG unavailable for scope unit name"),
            })?;
        let unit_name = format!("ofo-action-{suffix}.scope");

        let mut cmd = Command::new("systemd-run");
        cmd.arg("--user")
            .arg("--scope")
            .arg(format!("--unit={unit_name}"))
            .arg("--collect")
            .arg("--quiet");

        if let Some(dbus) = std::env::var_os("DBUS_SESSION_BUS_ADDRESS") {
            cmd.env("DBUS_SESSION_BUS_ADDRESS", dbus);
        }
        if let Some(xdg) = std::env::var_os("XDG_RUNTIME_DIR") {
            cmd.env("XDG_RUNTIME_DIR", xdg);
        }
        if let Some(display) = std::env::var_os("DISPLAY") {
            cmd.env("DISPLAY", display);
        }
        if let Some(wayland) = std::env::var_os("WAYLAND_DISPLAY") {
            cmd.env("WAYLAND_DISPLAY", wayland);
        }
        for (k, v) in &spec.env {
            cmd.arg(format!("--setenv={k}={v}"));
            cmd.env(k, v);
        }

        cmd.arg("--").arg(&spec.program).args(&spec.args);
        #[cfg(unix)]
        configure_new_pgid(&mut cmd);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = cmd.spawn().map_err(|source| ProcessError::Spawn {
            program: spec.program.clone(),
            source,
        })?;
        let raw_pid = child.id();
        let stdout_task = spawn_pipe_reader(child.stdout.take());
        let stderr_task = spawn_pipe_reader(child.stderr.take());

        let status = if !interruptible {
            let exit = child.wait().await?;
            ProcessStatus::Exited(exit.code().unwrap_or(-1))
        } else if *cancel_rx.borrow() {
            reap_systemd_scope(&unit_name, raw_pid, &mut child).await;
            ProcessStatus::Cancelled
        } else {
            tokio::select! {
                wait_res = child.wait() => {
                    let exit = wait_res?;
                    ProcessStatus::Exited(exit.code().unwrap_or(-1))
                }
                _ = tokio::time::sleep(timeout) => {
                    reap_systemd_scope(&unit_name, raw_pid, &mut child).await;
                    ProcessStatus::TimedOut
                }
                _ = wait_for_cancel(cancel_rx) => {
                    reap_systemd_scope(&unit_name, raw_pid, &mut child).await;
                    ProcessStatus::Cancelled
                }
            }
        };

        let stdout = finish_reader(stdout_task).await;
        let stderr = finish_reader(stderr_task).await;
        Ok(ProcessOutcome {
            status,
            stdout,
            stderr,
        })
    }

    async fn run_pgid(
        &self,
        spec: &CommandSpec,
        timeout: Duration,
        interruptible: bool,
        cancel_rx: &mut watch::Receiver<bool>,
    ) -> Result<ProcessOutcome, ProcessError> {
        let mut cmd = build_base_command(spec);
        #[cfg(unix)]
        configure_new_pgid(&mut cmd);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = cmd.spawn().map_err(|source| ProcessError::Spawn {
            program: spec.program.clone(),
            source,
        })?;
        let raw_pid = child.id();
        let stdout_task = spawn_pipe_reader(child.stdout.take());
        let stderr_task = spawn_pipe_reader(child.stderr.take());

        let status = if !interruptible {
            let exit = child.wait().await?;
            ProcessStatus::Exited(exit.code().unwrap_or(-1))
        } else if *cancel_rx.borrow() {
            reap_pgid(raw_pid, &mut child).await;
            ProcessStatus::Cancelled
        } else {
            tokio::select! {
                wait_res = child.wait() => {
                    let exit = wait_res?;
                    ProcessStatus::Exited(exit.code().unwrap_or(-1))
                }
                _ = tokio::time::sleep(timeout) => {
                    reap_pgid(raw_pid, &mut child).await;
                    ProcessStatus::TimedOut
                }
                _ = wait_for_cancel(cancel_rx) => {
                    reap_pgid(raw_pid, &mut child).await;
                    ProcessStatus::Cancelled
                }
            }
        };

        let stdout = finish_reader(stdout_task).await;
        let stderr = finish_reader(stderr_task).await;
        Ok(ProcessOutcome {
            status,
            stdout,
            stderr,
        })
    }
}

fn build_base_command(spec: &CommandSpec) -> Command {
    let mut cmd = Command::new(&spec.program);
    cmd.args(&spec.args);
    if let Some(dbus) = std::env::var_os("DBUS_SESSION_BUS_ADDRESS") {
        cmd.env("DBUS_SESSION_BUS_ADDRESS", dbus);
    }
    if let Some(xdg) = std::env::var_os("XDG_RUNTIME_DIR") {
        cmd.env("XDG_RUNTIME_DIR", xdg);
    }
    for (k, v) in &spec.env {
        cmd.env(k, v);
    }
    cmd
}

#[cfg(unix)]
fn configure_new_pgid(cmd: &mut Command) {
    // SAFETY: `rustix::process::setpgid(None, None)` is async-signal-safe and puts
    // the forked child into its own process group before `exec`.
    unsafe {
        cmd.pre_exec(|| rustix::process::setpgid(None, None).map_err(std::io::Error::from));
    }
}

async fn wait_for_cancel(cancel_rx: &mut watch::Receiver<bool>) {
    while !*cancel_rx.borrow() {
        if cancel_rx.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

async fn reap_systemd_scope(
    unit_name: &str,
    raw_pid: Option<u32>,
    child: &mut tokio::process::Child,
) {
    let _ = tokio::time::timeout(
        SYSTEMD_REAP_TIMEOUT,
        Command::new("systemctl")
            .args(["--user", "kill", "--signal=SIGKILL", unit_name])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .status(),
    )
    .await;
    let _ = tokio::time::timeout(
        SYSTEMD_REAP_TIMEOUT,
        Command::new("systemctl")
            .args(["--user", "stop", unit_name])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .status(),
    )
    .await;
    reap_pgid(raw_pid, child).await;
}

async fn reap_pgid(raw_pid: Option<u32>, child: &mut tokio::process::Child) {
    #[cfg(unix)]
    {
        use rustix::process::{Pid, Signal, kill_process_group};
        if let Some(pgid) = raw_pid
            .and_then(|p| i32::try_from(p).ok())
            .and_then(Pid::from_raw)
        {
            let _ = kill_process_group(pgid, Signal::TERM);
            if tokio::time::timeout(Duration::from_millis(50), child.wait())
                .await
                .is_err()
            {
                let _ = kill_process_group(pgid, Signal::KILL);
            } else {
                // Best-effort cleanup for any backgrounded descendants that outlived the leader.
                let _ = kill_process_group(pgid, Signal::KILL);
                return;
            }
        }
    }
    let _ = child.kill().await;
    let _ = child.wait().await;
}

fn spawn_pipe_reader<R>(stream: Option<R>) -> Option<tokio::task::JoinHandle<String>>
where
    R: AsyncRead + Unpin + Send + 'static,
{
    let mut stream = stream?;
    Some(tokio::spawn(async move {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        while buf.len() < MAX_CAPTURED_BYTES {
            match stream.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let take = n.min(MAX_CAPTURED_BYTES - buf.len());
                    buf.extend_from_slice(&chunk[..take]);
                }
            }
        }
        String::from_utf8_lossy(&buf).into_owned()
    }))
}

async fn finish_reader(handle: Option<tokio::task::JoinHandle<String>>) -> String {
    let Some(mut h) = handle else {
        return String::new();
    };
    match tokio::time::timeout(PIPE_DRAIN_TIMEOUT, &mut h).await {
        Ok(Ok(s)) => s,
        Ok(Err(_)) => String::new(),
        Err(_) => {
            // Detached descendant kept stdout/stderr open; abort async reader so we don't hang.
            h.abort();
            String::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn is_pid_alive(pid: i32) -> bool {
        #[cfg(unix)]
        {
            let Some(p) = rustix::process::Pid::from_raw(pid) else {
                return false;
            };
            if rustix::process::test_kill_process(p).is_ok() {
                // On Linux, also verify the process is not a zombie ('Z') or gone (ENOENT / ESRCH).
                #[cfg(target_os = "linux")]
                {
                    let stat_path = format!("/proc/{pid}/stat");
                    match std::fs::read_to_string(&stat_path) {
                        Ok(stat) => {
                            if let Some(after_comm) = stat.rsplit_once(')')
                                && after_comm.1.trim_start().starts_with('Z')
                            {
                                return false;
                            }
                        }
                        Err(_) => return false,
                    }
                }
                return true;
            }
            false
        }
        #[cfg(not(unix))]
        {
            let _ = pid;
            false
        }
    }

    #[tokio::test]
    async fn process_group_cancel_reaps_grandchild_sleep() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("pids.txt");
        let spec = CommandSpec::new("sh").args([
            "-c",
            "sleep 30 & child=$!; echo $$ > \"$1\"; echo $child >> \"$1\"; wait",
            "sh",
            pid_file.to_str().unwrap(),
        ]);

        let executor = ProcessExecutor::with_backend(ProcessBackend::ProcessGroupFallback);
        let (cancel_tx, cancel_rx) = watch::channel(false);

        let exec_handle = tokio::spawn(async move {
            executor
                .run(&spec, Duration::from_secs(15), true, cancel_rx)
                .await
        });

        // Wait for both parent shell and grandchild sleep PIDs to be written.
        // Each `echo` emits its line in a single write; 2s polling accommodates loaded CI hosts.
        let mut pids = Vec::new();
        for _ in 0..100 {
            if let Ok(text) = std::fs::read_to_string(&pid_file) {
                let parsed: Vec<i32> = text
                    .lines()
                    .filter_map(|l| l.trim().parse::<i32>().ok())
                    .collect();
                if parsed.len() == 2 {
                    pids = parsed;
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(pids.len(), 2, "expected shell and grandchild sleep PIDs");
        assert!(is_pid_alive(pids[0]));
        assert!(is_pid_alive(pids[1]));

        cancel_tx.send(true).unwrap();
        let outcome = exec_handle.await.unwrap().unwrap();
        assert_eq!(outcome.status, ProcessStatus::Cancelled);

        // Give OS a tiny moment if needed and verify entire tree is reaped.
        // Track each PID monotonically so a reused PID later cannot cause a false positive.
        let mut shell_alive = true;
        let mut child_alive = true;
        for _ in 0..100 {
            if shell_alive {
                shell_alive = is_pid_alive(pids[0]);
            }
            if child_alive {
                child_alive = is_pid_alive(pids[1]);
            }
            if !shell_alive && !child_alive {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(!shell_alive, "shell PID {} still alive", pids[0]);
        assert!(!child_alive, "grandchild sleep PID {} still alive", pids[1]);
    }

    #[tokio::test]
    async fn process_group_timeout_reaps_grandchild_sleep() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("pids.txt");
        let spec = CommandSpec::new("sh").args([
            "-c",
            "sleep 30 & child=$!; echo $$ > \"$1\"; echo $child >> \"$1\"; wait",
            "sh",
            pid_file.to_str().unwrap(),
        ]);

        let executor = ProcessExecutor::with_backend(ProcessBackend::ProcessGroupFallback);
        let (_cancel_tx, cancel_rx) = watch::channel(false);
        let outcome = executor
            .run(&spec, Duration::from_millis(200), true, cancel_rx)
            .await
            .unwrap();
        assert_eq!(outcome.status, ProcessStatus::TimedOut);

        let text = std::fs::read_to_string(&pid_file).unwrap();
        let pids: Vec<i32> = text
            .lines()
            .filter_map(|l| l.trim().parse::<i32>().ok())
            .collect();
        assert_eq!(pids.len(), 2);
        // Track each PID monotonically so a reused PID later cannot cause a false positive.
        let mut shell_alive = true;
        let mut child_alive = true;
        for _ in 0..100 {
            if shell_alive {
                shell_alive = is_pid_alive(pids[0]);
            }
            if child_alive {
                child_alive = is_pid_alive(pids[1]);
            }
            if !shell_alive && !child_alive {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(!shell_alive, "shell PID {} still alive", pids[0]);
        assert!(
            !child_alive,
            "grandchild sleep PID {} still alive (stat: {:?})",
            pids[1],
            std::fs::read_to_string(format!("/proc/{}/stat", pids[1])).ok()
        );
    }

    #[tokio::test]
    async fn non_interruptible_process_ignores_cancel_and_timeout() {
        let spec = CommandSpec::new("sh").args(["-c", "sleep 0.15; echo done"]);
        let executor = ProcessExecutor::with_backend(ProcessBackend::ProcessGroupFallback);
        let (cancel_tx, cancel_rx) = watch::channel(false);
        cancel_tx.send(true).unwrap();

        let outcome = executor
            .run(&spec, Duration::from_millis(10), false, cancel_rx)
            .await
            .unwrap();
        assert_eq!(outcome.status, ProcessStatus::Exited(0));
        assert_eq!(outcome.stdout.trim(), "done");
    }

    #[tokio::test]
    async fn preserves_dbus_session_bus_address() {
        let spec = CommandSpec::new("sh").args(["-c", "printf '%s' \"$DBUS_SESSION_BUS_ADDRESS\""]);
        let executor = ProcessExecutor::with_backend(ProcessBackend::ProcessGroupFallback);
        let (_tx, rx) = watch::channel(false);

        // Pass explicit env override if not set in test host environment.
        let mut spec_with_dbus = spec.clone();
        let expected = match std::env::var("DBUS_SESSION_BUS_ADDRESS") {
            Ok(v) => v,
            Err(_) => {
                let fallback = "unix:path=/tmp/ofo-test-dbus";
                spec_with_dbus
                    .env
                    .push(("DBUS_SESSION_BUS_ADDRESS".into(), fallback.into()));
                fallback.into()
            }
        };
        let outcome = executor
            .run(&spec_with_dbus, Duration::from_secs(2), true, rx)
            .await
            .unwrap();
        assert_eq!(outcome.status, ProcessStatus::Exited(0));
        assert_eq!(outcome.stdout, expected);
        let _ = Path::new("/proc");
    }
}
