//! `ofo`: command-line interface communicating with `ofod` over split `0600` local IPC sockets.

use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::{Parser, Subcommand, ValueEnum};
use libofo_node::{
    ADMIN_SOCK_NAME, CONTROL_SOCK_NAME, ControllerDb, IpcClient, Keystore, admin_ops,
    build_admin_frame, check_file_mode_0600,
};
use ofo_controller::{
    IntentPipeline, PeerDirectory, PeerInfo, PipelineInput, PipelineOutcome, SessionManager,
    UiSurfaceId,
};
use ofo_proto::pb;

#[derive(Debug, Parser)]
#[command(name = "ofo", about = "Control your own devices locally via Ofo")]
struct Cli {
    /// Override the Ofo data directory containing sockets and databases.
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,

    /// Emit machine-readable JSON output where supported.
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Run a command by capability ID or natural phrasing.
    Run {
        /// Explain how input would be parsed and authorized without executing.
        #[arg(long)]
        explain: bool,
        /// Target node ID or alias (defaults to the local node).
        #[arg(long)]
        target: Option<String>,
        /// Capability or phrase to execute.
        #[arg(required = true)]
        input: Vec<String>,
    },
    /// Start an interactive local command shell.
    Shell {
        /// Print parsing and policy trace for each line.
        #[arg(long)]
        trace: bool,
    },
    /// Start Pairing Mode or pair with a remote Peer.
    Pair {
        /// Pairing mode locked for the 90-second window.
        #[arg(long, value_enum, default_value = "short-code")]
        mode: PairModeArg,
        /// Remote Peer address (IP:PORT) when initiating pairing.
        addr: Option<String>,
    },
    /// View or manage per-Controller authorization grants.
    Policy {
        #[command(subcommand)]
        action: PolicyAction,
    },
    /// View or toggle Target discovery visibility.
    Visibility {
        #[arg(value_enum)]
        state: Option<VisibilityArg>,
    },
    /// Stop active remote Actions and block remote control (Tier 9), or clear the halt.
    Kill {
        /// Re-enable remote control on this Target (requires Target Admin auth).
        #[arg(long)]
        clear: bool,
    },
    /// Inspect or verify the hash-chained audit log.
    Log {
        /// Maximum number of recent entries to display.
        #[arg(long, default_value_t = 20)]
        limit: i64,
        /// Verify the BLAKE3 hash chain integrity across all entries.
        #[arg(long)]
        verify: bool,
    },
    /// Run local health, socket, keystore, and platform readiness checks.
    Doctor,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum PairModeArg {
    ShortCode,
    Qr,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum VisibilityArg {
    Discoverable,
    Hidden,
}

#[derive(Debug, Subcommand)]
enum PolicyAction {
    /// List current per-Controller policy grants.
    List,
    /// Set policy (`run`, `confirm`, `verify`, `off`) for a paired Controller and capability.
    Set {
        controller: String,
        capability: String,
        #[arg(value_enum)]
        policy: PolicyArg,
    },
    /// Revoke a paired Controller immediately.
    Revoke { controller_node_id: String },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum PolicyArg {
    Run,
    Confirm,
    Verify,
    Off,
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

fn format_ipc_connect_error(sock: &Path, err: &dyn std::fmt::Display) -> String {
    let msg = err.to_string();
    if msg.contains("No such file") || msg.contains("Connection refused") {
        format!(
            "ofod is not running or unreachable at {} ({msg}). Start `ofod` first.",
            sock.display()
        )
    } else if msg.contains("Permission denied") {
        format!(
            "permission denied connecting to {} ({msg}). Check socket ownership and 0600 mode.",
            sock.display()
        )
    } else {
        format!("connection failed on {}: {msg}", sock.display())
    }
}

fn print_frame_response(frame: &pb::Frame, json_output: bool) -> Result<(), String> {
    match &frame.body {
        Some(pb::frame::Body::Result(res)) => {
            if json_output {
                let mut map = serde_json::Map::new();
                map.insert(
                    "status".into(),
                    serde_json::Value::from(format!("{:?}", pb::Status::try_from(res.status))),
                );
                let values: serde_json::Map<String, serde_json::Value> = res
                    .values
                    .iter()
                    .map(|a| {
                        let v = match &a.value {
                            Some(pb::arg::Value::StringValue(s)) => serde_json::json!(s),
                            Some(pb::arg::Value::IntValue(n)) => serde_json::json!(n),
                            Some(pb::arg::Value::BoolValue(b)) => serde_json::json!(b),
                            Some(pb::arg::Value::BytesValue(b)) => serde_json::json!(b.len()),
                            None => serde_json::Value::Null,
                        };
                        (a.name.clone(), v)
                    })
                    .collect();
                map.insert("values".into(), serde_json::Value::Object(values));
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::Value::Object(map))
                        .unwrap_or_default()
                );
            } else {
                let status = pb::Status::try_from(res.status).unwrap_or(pb::Status::Unspecified);
                match status {
                    pb::Status::Ok => {
                        if res.values.is_empty() {
                            println!("Done.");
                        } else {
                            for arg in &res.values {
                                let v = match &arg.value {
                                    Some(pb::arg::Value::StringValue(s)) => s.clone(),
                                    Some(pb::arg::Value::IntValue(n)) => n.to_string(),
                                    Some(pb::arg::Value::BoolValue(b)) => b.to_string(),
                                    Some(pb::arg::Value::BytesValue(b)) => {
                                        format!("{} bytes", b.len())
                                    }
                                    None => "(empty)".into(),
                                };
                                println!("{}: {v}", arg.name);
                            }
                        }
                    }
                    pb::Status::KillPendingNonInterruptible => {
                        println!(
                            "Remote control stopped. Non-interruptible work is still finishing ({} pending).",
                            res.pending_request_ids.len()
                        );
                    }
                    other => {
                        println!("Finished with status {other:?}.");
                    }
                }
            }
            Ok(())
        }
        Some(pb::frame::Body::Error(err)) => {
            let code = pb::ErrorCode::try_from(err.code).unwrap_or(pb::ErrorCode::Unspecified);
            if json_output {
                println!(
                    "{}",
                    serde_json::json!({
                        "error_code": format!("{code:?}"),
                        "message": err.message,
                    })
                );
            }
            let prefix = match code {
                pb::ErrorCode::Denied => "Refused",
                pb::ErrorCode::Killed => "Halted",
                pb::ErrorCode::StaleToken => "Refused (token expired; retry manually)",
                _ => "Failed",
            };
            Err(format!("{prefix}: {}", err.message))
        }
        other => Err(format!("unexpected response from ofod: {other:?}")),
    }
}

async fn run_doctor(data_dir: &Path, json_output: bool) -> Result<(), String> {
    let control_sock = data_dir.join(CONTROL_SOCK_NAME);
    let admin_sock = data_dir.join(ADMIN_SOCK_NAME);
    let keyfile = data_dir.join("node.key");

    let control_exists = control_sock.exists();
    let admin_exists = admin_sock.exists();
    let key_exists = keyfile.exists();
    let key_mode_ok = key_exists && check_file_mode_0600(&keyfile).is_ok();
    let control_mode_ok = control_exists && check_file_mode_0600(&control_sock).is_ok();
    let admin_mode_ok = admin_exists && check_file_mode_0600(&admin_sock).is_ok();

    let daemon_ping = if control_exists {
        match IpcClient::connect(&control_sock).await {
            Ok(mut c) => c.ping().await.is_ok(),
            Err(_) => false,
        }
    } else {
        false
    };

    let polkit_ok = Path::new("/etc/polkit-1/rules.d").exists()
        || Path::new("/usr/share/polkit-1/rules.d").exists();

    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "data_dir": data_dir.display().to_string(),
                "control_sock": control_sock.display().to_string(),
                "control_sock_present": control_exists,
                "control_sock_mode_0600": control_mode_ok,
                "admin_sock": admin_sock.display().to_string(),
                "admin_sock_present": admin_exists,
                "admin_sock_mode_0600": admin_mode_ok,
                "daemon_responsive": daemon_ping,
                "keyfile_present": key_exists,
                "keyfile_mode_0600": key_mode_ok,
                "polkit_rules_dir_present": polkit_ok,
            }))
            .unwrap_or_default()
        );
    } else {
        println!("data dir:     {}", data_dir.display());
        println!(
            "control sock: {} ({}, 0600: {})",
            control_sock.display(),
            if control_exists { "present" } else { "missing" },
            if control_mode_ok { "ok" } else { "no" }
        );
        println!(
            "admin sock:   {} ({}, 0600: {})",
            admin_sock.display(),
            if admin_exists { "present" } else { "missing" },
            if admin_mode_ok { "ok" } else { "no" }
        );
        println!(
            "daemon ping:  {}",
            if daemon_ping { "ok" } else { "unreachable" }
        );
        println!(
            "keyfile:      {} (0600: {})",
            if key_exists { "present" } else { "missing" },
            if key_mode_ok { "ok" } else { "no" }
        );
        println!(
            "polkit dir:   {}",
            if polkit_ok { "present" } else { "absent" }
        );
    }

    Ok(())
}

async fn send_admin(
    data_dir: &Path,
    cap: &str,
    args: Vec<pb::Arg>,
    json: bool,
) -> Result<(), String> {
    let admin_sock = data_dir.join(ADMIN_SOCK_NAME);
    let mut client = IpcClient::connect(&admin_sock)
        .await
        .map_err(|e| format_ipc_connect_error(&admin_sock, &e))?;
    let resp = client
        .request(build_admin_frame(cap, args))
        .await
        .map_err(|e| format!("admin request failed: {e}"))?;
    print_frame_response(&resp, json)
}

fn random_16() -> Result<Vec<u8>, String> {
    let mut buf = [0u8; 16];
    getrandom::getrandom(&mut buf).map_err(|e| format!("failed to generate request ID: {e}"))?;
    Ok(buf.to_vec())
}

fn load_local_directory(data_dir: &Path) -> PeerDirectory {
    let mut self_id = [0u8; 32];
    let mut self_label = "local".to_owned();
    let ks = Keystore::for_data_dir(data_dir);
    if ks.key_path().exists()
        && let Ok(identity) = ks.load()
    {
        self_id = *identity.node_id();
        self_label = identity.display_id().to_owned();
    }

    let mut dir = PeerDirectory::new(self_id, self_label, false);
    let cdb_path = data_dir.join("controller.db");
    if cdb_path.exists()
        && let Ok(cdb) = ControllerDb::open(&cdb_path)
        && let Ok(peers) = cdb.list_peers(false)
    {
        for p in peers {
            let label = if p.name.is_empty() {
                p.display_id
            } else {
                p.name
            };
            dir.upsert_peer(PeerInfo::new(p.node_id, label));
        }
    }
    dir
}

async fn send_control_command(
    data_dir: &Path,
    target_node: [u8; 32],
    cap: &str,
    args: Vec<pb::Arg>,
    dry_run: bool,
    json: bool,
) -> Result<(), String> {
    let control_sock = data_dir.join(CONTROL_SOCK_NAME);
    let mut client = IpcClient::connect(&control_sock)
        .await
        .map_err(|e| format_ipc_connect_error(&control_sock, &e))?;

    let freshness_token = if cap == "control.kill" {
        Vec::new()
    } else {
        let tok_resp = client
            .request(pb::Frame {
                freshness_token: None,
                body: Some(pb::frame::Body::TokenRefresh(pb::TokenRefresh {})),
            })
            .await
            .map_err(|e| format!("failed to obtain freshness token: {e}"))?;
        tok_resp.freshness_token.unwrap_or_default()
    };

    let issued_at_unix_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0);

    let frame = pb::Frame {
        freshness_token: None,
        body: Some(pb::frame::Body::Command(pb::Command {
            meta: Some(pb::RequestMeta {
                id: random_16()?,
                protocol_version: u32::from(ofo_proto::PROTOCOL_VERSION),
                target_node: target_node.to_vec(),
                freshness_token,
                user_id: String::new(),
                auth_method: pb::AuthMethod::Unspecified as i32,
                origin: pb::Origin::Text as i32,
                issued_at_unix_ms,
                dry_run,
            }),
            batch_id: None,
            capability: cap.to_owned(),
            args,
        })),
    };
    let frames = client
        .request_until_terminal(frame)
        .await
        .map_err(|e| format!("command failed: {e}"))?;
    if let Some(last) = frames.last() {
        print_frame_response(last, json)?;
    }
    Ok(())
}

async fn dispatch_pipeline_output(
    data_dir: &Path,
    output: ofo_controller::PipelineOutput,
    json: bool,
    trace: bool,
) -> Result<(), String> {
    if trace {
        println!("{}", output.trace.format_explain());
    }
    match output.outcome {
        PipelineOutcome::Ready(cmd) => {
            let target_node = cmd
                .target
                .nodes()
                .first()
                .map(|n| n.node_id)
                .unwrap_or([0u8; 32]);
            send_control_command(
                data_dir,
                target_node,
                cmd.capability.as_str(),
                cmd.to_proto_args(),
                false,
                json,
            )
            .await
        }
        PipelineOutcome::NeedsConfirmation { prompt, .. } => {
            println!("{prompt}");
            Ok(())
        }
        PipelineOutcome::ConfirmationDecision {
            challenge_id,
            approved,
            ..
        } => {
            let control_sock = data_dir.join(CONTROL_SOCK_NAME);
            let mut client = IpcClient::connect(&control_sock)
                .await
                .map_err(|e| format_ipc_connect_error(&control_sock, &e))?;
            let frame = pb::Frame {
                freshness_token: None,
                body: Some(pb::frame::Body::ConfirmationReply(pb::ConfirmationReply {
                    challenge_id: challenge_id.to_vec(),
                    approved,
                    otp: None,
                })),
            };
            let frames = client
                .request_until_terminal(frame)
                .await
                .map_err(|e| format!("confirmation failed: {e}"))?;
            if let Some(last) = frames.last() {
                print_frame_response(last, json)?;
            }
            Ok(())
        }
        PipelineOutcome::Cancel { .. } => {
            let control_sock = data_dir.join(CONTROL_SOCK_NAME);
            let mut client = IpcClient::connect(&control_sock)
                .await
                .map_err(|e| format_ipc_connect_error(&control_sock, &e))?;
            let frame = pb::Frame {
                freshness_token: None,
                body: Some(pb::frame::Body::Cancel(pb::Cancel { what: None })),
            };
            let frames = client
                .request_until_terminal(frame)
                .await
                .map_err(|e| format!("cancel failed: {e}"))?;
            if let Some(last) = frames.last() {
                print_frame_response(last, json)?;
            }
            Ok(())
        }
        PipelineOutcome::NeedsClarification { prompt, .. } => {
            println!("{prompt}");
            Ok(())
        }
        PipelineOutcome::Refused { message, .. } => Err(message),
        PipelineOutcome::TargetError(err) => Err(err.to_string()),
        PipelineOutcome::Unmatched { message } => Err(message),
    }
}

async fn run_cli(cli: Cli) -> Result<(), String> {
    let data_dir = cli.data_dir.unwrap_or_else(default_data_dir);
    let json = cli.json;

    match cli.command {
        Commands::Doctor => run_doctor(&data_dir, json).await,
        Commands::Visibility { state } => match state {
            None => send_admin(&data_dir, admin_ops::VISIBILITY_GET, Vec::new(), json).await,
            Some(s) => {
                let val = match s {
                    VisibilityArg::Discoverable => "discoverable",
                    VisibilityArg::Hidden => "hidden",
                };
                send_admin(
                    &data_dir,
                    admin_ops::VISIBILITY_SET,
                    vec![str_arg("visibility", val)],
                    json,
                )
                .await
            }
        },
        Commands::Kill { clear } => {
            if clear {
                send_admin(
                    &data_dir,
                    admin_ops::KILL_SET,
                    vec![bool_arg("killed", false)],
                    json,
                )
                .await
            } else {
                let dir = load_local_directory(&data_dir);
                send_control_command(
                    &data_dir,
                    dir.self_node_id(),
                    "control.kill",
                    Vec::new(),
                    false,
                    json,
                )
                .await
            }
        }
        Commands::Pair { mode, addr } => {
            let mode_str = match mode {
                PairModeArg::ShortCode => "short_code",
                PairModeArg::Qr => "qr",
            };
            let mut args = vec![str_arg("mode", mode_str)];
            if let Some(a) = addr {
                args.push(str_arg("addr", a));
            }
            send_admin(&data_dir, admin_ops::PAIR_START, args, json).await
        }
        Commands::Policy { action } => match action {
            PolicyAction::List => {
                send_admin(&data_dir, admin_ops::POLICY_LIST, Vec::new(), json).await
            }
            PolicyAction::Set {
                controller,
                capability,
                policy,
            } => {
                let policy_str = match policy {
                    PolicyArg::Run => "run",
                    PolicyArg::Confirm => "confirm",
                    PolicyArg::Verify => "verify",
                    PolicyArg::Off => "off",
                };
                send_admin(
                    &data_dir,
                    admin_ops::POLICY_SET,
                    vec![
                        str_arg("controller", controller),
                        str_arg("capability", capability),
                        str_arg("policy", policy_str),
                    ],
                    json,
                )
                .await
            }
            PolicyAction::Revoke { controller_node_id } => {
                send_admin(
                    &data_dir,
                    admin_ops::PAIR_REVOKE,
                    vec![str_arg("controller_node_id", controller_node_id)],
                    json,
                )
                .await
            }
        },
        Commands::Log { limit, verify } => {
            if verify {
                send_admin(&data_dir, admin_ops::AUDIT_VERIFY, Vec::new(), json).await
            } else {
                send_admin(
                    &data_dir,
                    admin_ops::AUDIT_LIST,
                    vec![int_arg("limit", limit)],
                    json,
                )
                .await
            }
        }
        Commands::Run {
            explain,
            target,
            input,
        } => {
            let phrase = input.join(" ");
            let directory = load_local_directory(&data_dir);
            let mut sessions = SessionManager::new();
            let pipeline = IntentPipeline::new();
            let mut pi = PipelineInput::from_text(&phrase);
            if let Some(t) = target {
                pi = pi.with_target(t);
            }
            if explain {
                let output = pipeline.evaluate(&UiSurfaceId::Cli, &mut sessions, &directory, &pi);
                print!("{}", output.trace.format_explain());
                if !output.message.is_empty() {
                    println!("{}", output.message);
                }
                return Ok(());
            }
            // Allow direct built-in capability IDs in addition to natural phrasing.
            if let Some(def) = ofo_catalog::lookup(&phrase) {
                return send_control_command(
                    &data_dir,
                    directory.self_node_id(),
                    def.id,
                    Vec::new(),
                    false,
                    json,
                )
                .await;
            }
            let output = pipeline.evaluate(&UiSurfaceId::Cli, &mut sessions, &directory, &pi);
            dispatch_pipeline_output(&data_dir, output, json, false).await
        }
        Commands::Shell { trace } => {
            let directory = load_local_directory(&data_dir);
            let mut sessions = SessionManager::new();
            let pipeline = IntentPipeline::new();
            let stdin = io::stdin();
            let mut stdout = io::stdout();
            println!("Ofo local shell. Type `exit` or Ctrl-D to quit.");
            loop {
                print!("ofo> ");
                let _ = stdout.flush();
                let mut line = String::new();
                let read = stdin
                    .lock()
                    .read_line(&mut line)
                    .map_err(|e| format!("failed to read input: {e}"))?;
                if read == 0 {
                    break;
                }
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if trimmed == "exit" || trimmed == "quit" {
                    break;
                }
                let output = pipeline.evaluate(
                    &UiSurfaceId::Cli,
                    &mut sessions,
                    &directory,
                    &PipelineInput::from_text(trimmed),
                );
                if let Err(err) = dispatch_pipeline_output(&data_dir, output, json, trace).await {
                    eprintln!("{err}");
                }
            }
            Ok(())
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    if let Err(err) = run_cli(cli).await {
        eprintln!("{err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
