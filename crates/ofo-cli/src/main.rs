//! `ofo`: command-line interface communicating with `ofod` over split `0600` local IPC sockets.

use std::io::{self, BufRead, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::{Parser, Subcommand, ValueEnum};
use libofo_node::{
    AuditDb, ControllerDb, IpcClient, Keystore, NodeMode, OfoNode, PersistedTransportConfig,
    QrPairingPayload, admin_ops, build_admin_frame, check_file_mode_0600, pair_with_qr,
    pair_with_short_code, resolve_advertisable_lan_addrs, resolve_ipc_socket_paths,
    verify_secure_ipc_socket,
};
use ofo_controller::{
    IntentPipeline, PeerDirectory, PeerInfo, PipelineInput, PipelineOutcome, SessionManager,
    TargetRef, UiSurfaceId,
};
use ofo_proto::{DEFAULT_TCP_PORT, pb};

#[derive(Debug, Parser)]
#[command(name = "ofo", about = "Control your own devices locally via Ofo")]
struct Cli {
    /// Override the Ofo data directory containing databases and node.key.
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
        /// Friendly local alias for the remote Peer when initiating pairing.
        #[arg(long)]
        name: Option<String>,
        /// Scanned QR payload JSON when initiating `--mode qr` pairing.
        #[arg(long)]
        qr: Option<String>,
        /// Confirm (`true`) or reject (`false`) an active incoming Target SAS code.
        #[arg(long)]
        approve_sas: Option<bool>,
        /// Remote Peer address (IP:PORT) when initiating pairing from this Controller.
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
        /// Target node ID, alias, or group (defaults to the local node).
        #[arg(long)]
        target: Option<String>,
        /// Re-enable remote control on this local Target (requires Target Admin auth).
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
    /// Voice capture commands over control.sock.
    Voice {
        #[command(subcommand)]
        action: VoiceAction,
    },
}

#[derive(Debug, Subcommand)]
enum VoiceAction {
    /// Start push-to-talk on a single control.sock connection, stop on Enter, cancel on Ctrl+C.
    Listen {
        /// InteractionSession surface identifier for ephemeral preview routing.
        #[arg(long, default_value = "cli")]
        surface: String,
    },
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
    #[cfg(target_os = "macos")]
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join("Library/Application Support/ofo");
    }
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

#[derive(Default)]
struct DaemonStatusSnapshot {
    reachable: bool,
    mode: Option<String>,
    display_id: Option<String>,
    visibility: Option<String>,
    killed: Option<bool>,
    peer_count: Option<i64>,
    listening_port: Option<u16>,
    advertised_hostname: Option<String>,
}

async fn query_admin_status(admin_sock: &Path) -> DaemonStatusSnapshot {
    let mut snap = DaemonStatusSnapshot::default();
    let Ok(mut client) = IpcClient::connect(admin_sock).await else {
        return snap;
    };
    let Ok(resp) = client
        .request(build_admin_frame(admin_ops::STATUS, Vec::new()))
        .await
    else {
        return snap;
    };
    let Some(pb::frame::Body::Result(res)) = resp.body else {
        return snap;
    };
    snap.reachable = true;
    for arg in res.values {
        match (arg.name.as_str(), arg.value) {
            ("mode", Some(pb::arg::Value::StringValue(s))) => snap.mode = Some(s),
            ("display_id", Some(pb::arg::Value::StringValue(s))) => snap.display_id = Some(s),
            ("visibility", Some(pb::arg::Value::StringValue(s))) => snap.visibility = Some(s),
            ("killed", Some(pb::arg::Value::BoolValue(b))) => snap.killed = Some(b),
            ("peer_count", Some(pb::arg::Value::IntValue(n))) => snap.peer_count = Some(n),
            ("listening_port", Some(pb::arg::Value::IntValue(p))) => {
                snap.listening_port = u16::try_from(p).ok();
            }
            ("advertised_hostname", Some(pb::arg::Value::StringValue(s))) => {
                snap.advertised_hostname = Some(s);
            }
            _ => {}
        }
    }
    snap
}

fn check_mdns_socket_reachability() -> (&'static str, String) {
    match UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)) {
        Err(err) if err.kind() == io::ErrorKind::PermissionDenied => (
            "permission_denied",
            "blocked by OS permissions (PermissionDenied on local UDP socket)".into(),
        ),
        Err(err) => ("error", format!("UDP socket check failed: {err}")),
        Ok(sock) => {
            let mdns_group = Ipv4Addr::new(224, 0, 0, 251);
            match sock.join_multicast_v4(&mdns_group, &Ipv4Addr::UNSPECIFIED) {
                Ok(()) => ("ok", "ok (UDP/5353 multicast permitted)".into()),
                Err(err) if err.kind() == io::ErrorKind::PermissionDenied => (
                    "permission_denied",
                    "blocked by OS permissions (PermissionDenied joining mDNS multicast 224.0.0.251)"
                        .into(),
                ),
                Err(err) => (
                    "unavailable",
                    format!(
                        "UDP socket permitted, multicast join unavailable ({err}); LAN discovery may rely on cached endpoints"
                    ),
                ),
            }
        }
    }
}

fn detect_linux_firewall_tools() -> (Vec<&'static str>, bool) {
    let candidates = ["ufw", "firewall-cmd", "nft"];
    let mut found = Vec::new();
    if let Some(path_var) = std::env::var_os("PATH") {
        let dirs: Vec<PathBuf> = std::env::split_paths(&path_var).collect();
        for bin in candidates {
            if dirs.iter().any(|dir| dir.join(bin).is_file()) {
                found.push(bin);
            }
        }
    }
    let kernel_filter_active = Path::new("/sys/module/nf_tables").exists()
        || Path::new("/proc/net/ip_tables_names").exists();
    (found, kernel_filter_active)
}

async fn run_doctor(data_dir: &Path, json_output: bool) -> Result<(), String> {
    let ipc_paths = resolve_ipc_socket_paths().map_err(|e| e.to_string())?;
    let control_sock = ipc_paths.control;
    let admin_sock = ipc_paths.admin;
    let keyfile = data_dir.join("node.key");
    let audit_db_path = data_dir.join("audit.db");

    let control_exists = control_sock.exists();
    let admin_exists = admin_sock.exists();
    let key_exists = keyfile.exists();
    let key_mode_ok = key_exists && check_file_mode_0600(&keyfile).is_ok();
    let control_mode_ok = control_exists && verify_secure_ipc_socket(&control_sock).is_ok();
    let admin_mode_ok = admin_exists && verify_secure_ipc_socket(&admin_sock).is_ok();

    let daemon_ping = if control_exists {
        match IpcClient::connect(&control_sock).await {
            Ok(mut c) => c.ping().await.is_ok(),
            Err(_) => false,
        }
    } else {
        false
    };

    let admin_status = if admin_exists {
        query_admin_status(&admin_sock).await
    } else {
        DaemonStatusSnapshot::default()
    };

    let transport_cfg = PersistedTransportConfig::load(data_dir);
    let (transport_port, transport_port_note) = match (&admin_status.listening_port, &transport_cfg)
    {
        (Some(live_port), Ok(Some(cfg))) => (
            *live_port,
            format!(
                "{live_port} (persisted fallback from {} in transport.json)",
                cfg.fallback_from.unwrap_or(DEFAULT_TCP_PORT)
            ),
        ),
        (Some(live_port), _) => {
            let note = if *live_port == DEFAULT_TCP_PORT {
                format!("{live_port} (default)")
            } else {
                format!("{live_port} (live listener)")
            };
            (*live_port, note)
        }
        (None, Ok(Some(cfg))) => (
            cfg.port,
            format!(
                "{} (persisted fallback from {} in transport.json)",
                cfg.port,
                cfg.fallback_from.unwrap_or(DEFAULT_TCP_PORT)
            ),
        ),
        (None, Ok(None)) => (
            DEFAULT_TCP_PORT,
            format!("{DEFAULT_TCP_PORT} (default; no transport.json fallback needed)"),
        ),
        (None, Err(err)) => (
            DEFAULT_TCP_PORT,
            format!("{DEFAULT_TCP_PORT} (transport.json unreadable: {err})"),
        ),
    };

    let lan_addrs: Vec<String> = resolve_advertisable_lan_addrs(SocketAddr::new(
        IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        transport_port,
    ))
    .into_iter()
    .map(|a| a.to_string())
    .collect();

    let (mdns_status_code, mdns_status_detail) = check_mdns_socket_reachability();

    let mdns_privacy_status = if admin_status.mode.as_deref() == Some("controller") {
        "silent (controller-only mode; never emits mDNS broadcasts)".to_owned()
    } else if admin_status.visibility.as_deref() == Some("hidden") {
        "silent (visibility is hidden; zero mDNS broadcast)".to_owned()
    } else if let Some(host) = &admin_status.advertised_hostname {
        format!(
            "{host} (ephemeral randomized hostname; run `ofo visibility hidden` on untrusted Wi-Fi)"
        )
    } else if admin_status.reachable {
        "silent (mDNS advertiser inactive; run `ofo visibility hidden` on untrusted Wi-Fi)"
            .to_owned()
    } else {
        "not running (ephemeral randomized `ofo-<rand>.local.` when discoverable; use `ofo visibility hidden` on untrusted Wi-Fi)".to_owned()
    };

    let (firewall_tools, kernel_filter_active) = detect_linux_firewall_tools();
    let firewall_note = if firewall_tools.is_empty() && !kernel_filter_active {
        "no local firewall CLI detected; ensure trusted LAN allows TCP/15615 (or persisted port) and UDP/5353".to_owned()
    } else {
        let tools_label = if firewall_tools.is_empty() {
            "kernel packet filter".to_owned()
        } else {
            firewall_tools.join(", ")
        };
        format!(
            "detected {tools_label}; if remote connections time out on a trusted LAN, allow TCP/{transport_port} and UDP/5353"
        )
    };

    let audit_exists = audit_db_path.exists();
    let (audit_integrity, audit_entries, audit_error) = if audit_exists {
        match AuditDb::open(&audit_db_path).and_then(|db| db.verify_integrity()) {
            Ok(report) => (Some("ok"), Some(report.entry_count), None),
            Err(libofo_node::NodeError::AuditAnchorUnavailable(msg)) => {
                (Some("unavailable"), None, Some(msg))
            }
            Err(err) => (Some("failed"), None, Some(err.to_string())),
        }
    } else {
        (None, None, None)
    };

    let troubleshooting_note = "If a paired peer is reachable on the LAN but silently drops connections, its Noise_IK handshake counter may be out of sync; re-pair both devices with `ofo pair`.";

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
                "admin_status": {
                    "reachable": admin_status.reachable,
                    "mode": admin_status.mode,
                    "display_id": admin_status.display_id,
                    "visibility": admin_status.visibility,
                    "killed": admin_status.killed,
                    "peer_count": admin_status.peer_count,
                    "listening_port": admin_status.listening_port,
                    "advertised_hostname": admin_status.advertised_hostname,
                },
                "transport_port": transport_port,
                "transport_port_note": transport_port_note,
                "lan_addresses": lan_addrs,
                "mdns_udp_5353_status": mdns_status_code,
                "mdns_udp_5353_detail": mdns_status_detail,
                "mdns_privacy_status": mdns_privacy_status,
                "firewall_tools": firewall_tools,
                "kernel_filter_active": kernel_filter_active,
                "firewall_note": firewall_note,
                "audit_db_present": audit_exists,
                "audit_integrity": audit_integrity,
                "audit_entry_count": audit_entries,
                "audit_error": audit_error,
                "keyfile_present": key_exists,
                "keyfile_mode_0600": key_mode_ok,
                "polkit_rules_dir_present": polkit_ok,
                "troubleshooting_note": troubleshooting_note,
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
        if admin_status.reachable {
            println!(
                "node status:  {} (mode: {}, visibility: {}, killed: {}, peers: {})",
                admin_status.display_id.as_deref().unwrap_or("unknown"),
                admin_status.mode.as_deref().unwrap_or("unknown"),
                admin_status.visibility.as_deref().unwrap_or("n/a"),
                admin_status
                    .killed
                    .map(|k| if k { "yes" } else { "no" })
                    .unwrap_or("n/a"),
                admin_status
                    .peer_count
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "n/a".into()),
            );
        } else {
            println!("node status:  admin.sock unreachable");
        }
        println!("tcp port:     {transport_port_note}");
        println!(
            "lan addrs:    {}",
            if lan_addrs.is_empty() {
                "none".into()
            } else {
                lan_addrs.join(", ")
            }
        );
        println!("mdns socket:  {mdns_status_detail}");
        println!("mdns privacy: {mdns_privacy_status}");
        println!("firewall:     {firewall_note}");
        println!(
            "audit chain:  {}",
            match (audit_integrity, audit_entries, &audit_error) {
                (Some("ok"), Some(count), _) => format!("ok ({count} entries verified)"),
                (Some(_), _, Some(err)) => format!("failed ({err})"),
                _ => "absent".into(),
            }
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
        println!("note:         {troubleshooting_note}");
    }

    Ok(())
}

async fn send_admin(
    _data_dir: &Path,
    cap: &str,
    args: Vec<pb::Arg>,
    json: bool,
) -> Result<(), String> {
    let admin_sock = resolve_ipc_socket_paths().map_err(|e| e.to_string())?.admin;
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

    let cdb_path = data_dir.join("controller.db");
    let tdb_path = data_dir.join("target.db");
    let self_is_controller_only = cdb_path.exists() && !tdb_path.exists();

    let mut dir = PeerDirectory::new(self_id, self_label, self_is_controller_only);
    if cdb_path.exists()
        && let Ok(cdb) = ControllerDb::open(&cdb_path)
        && let Ok(peers) = cdb.list_peers(false)
    {
        for p in peers {
            let (label, alias) = if p.name.is_empty() {
                (p.display_id, None)
            } else if p.name != p.display_id {
                (p.name, Some(p.display_id))
            } else {
                (p.name, None)
            };
            let mut info = PeerInfo::new(p.node_id, label);
            if let Some(a) = alias {
                info = info.with_aliases([a]);
            }
            dir.upsert_peer(info);
        }
    }
    dir
}

async fn send_control_command(
    _data_dir: &Path,
    target_node: [u8; 32],
    batch_id: Option<Vec<u8>>,
    cap: &str,
    args: Vec<pb::Arg>,
    dry_run: bool,
    json: bool,
) -> Result<(), String> {
    let control_sock = resolve_ipc_socket_paths()
        .map_err(|e| e.to_string())?
        .control;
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
            batch_id,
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

async fn fan_out_control_command(
    data_dir: &Path,
    target_nodes: &[[u8; 32]],
    cap: &str,
    args: Vec<pb::Arg>,
    dry_run: bool,
    json: bool,
) -> Result<(), String> {
    let shared_batch_id = if target_nodes.len() > 1 {
        Some(random_16()?)
    } else {
        None
    };
    for &target_node in target_nodes {
        send_control_command(
            data_dir,
            target_node,
            shared_batch_id.clone(),
            cap,
            args.clone(),
            dry_run,
            json,
        )
        .await?;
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
            let target_nodes: Vec<[u8; 32]> =
                cmd.target.nodes().iter().map(|n| n.node_id).collect();
            fan_out_control_command(
                data_dir,
                &target_nodes,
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
            let control_sock = resolve_ipc_socket_paths()
                .map_err(|e| e.to_string())?
                .control;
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
            let control_sock = resolve_ipc_socket_paths()
                .map_err(|e| e.to_string())?
                .control;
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
        Commands::Voice { action } => match action {
            VoiceAction::Listen { surface } => run_voice_listen(&data_dir, &surface, json).await,
        },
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
        Commands::Kill { target, clear } => {
            if clear {
                if target.is_some() {
                    return Err(
                        "Refused: clearing a Tier 9 halt is strictly a local Target Admin action (`ofo kill --clear` on that device)."
                            .into(),
                    );
                }
                send_admin(
                    &data_dir,
                    admin_ops::KILL_LOCAL,
                    vec![bool_arg("killed", false)],
                    json,
                )
                .await
            } else {
                let dir = load_local_directory(&data_dir);
                let target_nodes: Vec<[u8; 32]> = match dir.resolve(target.as_deref()) {
                    Ok(TargetRef::Node(node)) => vec![node.node_id],
                    Ok(TargetRef::Group { members, .. }) => {
                        members.into_iter().map(|m| m.node_id).collect()
                    }
                    Err(err) => return Err(format!("Refused: {err}")),
                };
                fan_out_control_command(
                    &data_dir,
                    &target_nodes,
                    "control.kill",
                    Vec::new(),
                    false,
                    json,
                )
                .await
            }
        }
        Commands::Pair {
            mode,
            name,
            qr,
            approve_sas,
            addr,
        } => {
            if let Some(approved) = approve_sas {
                return send_admin(
                    &data_dir,
                    admin_ops::PAIR_CONFIRM,
                    vec![bool_arg("approved", approved)],
                    json,
                )
                .await;
            }

            if addr.is_some() || qr.is_some() {
                let node = OfoNode::open(&data_dir, NodeMode::Controller)
                    .map_err(|e| format!("Failed to open local Controller storage: {e}"))?;
                let peer_alias = name.unwrap_or_default();

                let print_outcome = |outcome: libofo_node::PairingOutcome| {
                    if json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&serde_json::json!({
                                "status": "paired",
                                "peer_display_id": outcome.peer_display_id,
                                "addr": outcome.remote_addr.to_string(),
                            }))
                            .unwrap_or_default()
                        );
                    } else {
                        println!(
                            "Paired with {} at {}. Grant permissions on that device before sending commands.",
                            outcome.peer_display_id, outcome.remote_addr
                        );
                    }
                };

                match mode {
                    PairModeArg::ShortCode => {
                        let raw_addr = addr.ok_or_else(|| {
                            "Provide a Target address (`ofo pair IP:PORT`) to pair by short code."
                                .to_string()
                        })?;
                        let sock_addr: SocketAddr = raw_addr.parse().map_err(|e| {
                            format!("Invalid Target address `{raw_addr}` (expected IP:PORT): {e}")
                        })?;
                        let outcome = pair_with_short_code(
                            &node,
                            sock_addr,
                            &peer_alias,
                            |peer_display, sas_code| async move {
                                print!(
                                    "Pairing code for {peer_display}: {sas_code}\nDoes this match the code on the target device? [y/N]: "
                                );
                                let _ = io::stdout().flush();
                                let read_res = tokio::task::spawn_blocking(|| {
                                    let mut l = String::new();
                                    io::stdin().lock().read_line(&mut l).map(|_| l)
                                })
                                .await;
                                let line = match read_res {
                                    Ok(Ok(l)) => l,
                                    _ => return false,
                                };
                                matches!(
                                    line.trim().to_ascii_lowercase().as_str(),
                                    "y" | "yes"
                                )
                            },
                        )
                        .await
                        .map_err(|e| e.to_string())?;

                        print_outcome(outcome);
                        Ok(())
                    }
                    PairModeArg::Qr => {
                        let qr_raw = qr.ok_or_else(|| {
                            "Provide the scanned QR payload via `--qr '<json>'` for QR pairing."
                                .to_string()
                        })?;
                        let payload =
                            QrPairingPayload::decode_compact(&qr_raw).map_err(|e| e.to_string())?;
                        let override_addr = match addr {
                            Some(raw_addr) => Some(raw_addr.parse::<SocketAddr>().map_err(|e| {
                                format!(
                                    "Invalid Target address `{raw_addr}` (expected IP:PORT): {e}"
                                )
                            })?),
                            None => None,
                        };
                        let outcome = pair_with_qr(&node, &payload, override_addr, &peer_alias)
                            .await
                            .map_err(|e| e.to_string())?;

                        print_outcome(outcome);
                        Ok(())
                    }
                }
            } else {
                let pattern_str = match mode {
                    PairModeArg::ShortCode => "short_code",
                    PairModeArg::Qr => "qr",
                };
                send_admin(
                    &data_dir,
                    admin_ops::PAIR_START,
                    vec![str_arg("pattern", pattern_str)],
                    json,
                )
                .await
            }
        }
        Commands::Policy { action } => match action {
            PolicyAction::List => {
                send_admin(&data_dir, admin_ops::GRANT_LIST, Vec::new(), json).await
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
                    admin_ops::GRANT_SET,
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
            if let Some(t) = target.clone() {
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
                let target_nodes: Vec<[u8; 32]> = match directory.resolve(target.as_deref()) {
                    Ok(TargetRef::Node(node)) => vec![node.node_id],
                    Ok(TargetRef::Group { members, .. }) => {
                        members.into_iter().map(|m| m.node_id).collect()
                    }
                    Err(err) => return Err(format!("Refused: {err}")),
                };
                return fan_out_control_command(
                    &data_dir,
                    &target_nodes,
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

fn make_voice_cmd(capability: &str, args: Vec<pb::Arg>) -> pb::Frame {
    let mut id = [0u8; 16];
    let _ = getrandom::getrandom(&mut id);
    pb::Frame {
        freshness_token: None,
        body: Some(pb::frame::Body::Command(pb::Command {
            meta: Some(pb::RequestMeta {
                id: id.to_vec(),
                protocol_version: 1,
                target_node: Vec::new(),
                freshness_token: Vec::new(),
                user_id: String::new(),
                auth_method: pb::AuthMethod::DeviceUnlock as i32,
                origin: pb::Origin::Voice as i32,
                issued_at_unix_ms: 0,
                dry_run: false,
            }),
            capability: capability.to_owned(),
            args,
            batch_id: None,
        })),
    }
}

fn print_voice_event(ev: &pb::Event, json_output: bool) {
    if json_output {
        let mut values = serde_json::Map::new();
        for arg in &ev.values {
            let v = match &arg.value {
                Some(pb::arg::Value::StringValue(s)) => serde_json::json!(s),
                Some(pb::arg::Value::IntValue(n)) => serde_json::json!(n),
                Some(pb::arg::Value::BoolValue(b)) => serde_json::json!(b),
                Some(pb::arg::Value::BytesValue(b)) => serde_json::json!(b.len()),
                None => serde_json::Value::Null,
            };
            values.insert(arg.name.clone(), v);
        }
        println!(
            "{}",
            serde_json::json!({
                "event": ev.name,
                "values": values,
            })
        );
        return;
    }

    if ev.name == "voice.preview" {
        let heard = ev
            .values
            .iter()
            .find(|a| a.name == "heard_text")
            .and_then(|a| match &a.value {
                Some(pb::arg::Value::StringValue(s)) => Some(s.as_str()),
                _ => None,
            })
            .unwrap_or("");
        let dispatched = ev
            .values
            .iter()
            .find(|a| a.name == "dispatched_message")
            .and_then(|a| match &a.value {
                Some(pb::arg::Value::StringValue(s)) => Some(s.as_str()),
                _ => None,
            })
            .unwrap_or("");
        println!("Heard: {heard} -> Dispatched: {dispatched}");
        return;
    }

    let details: Vec<String> = ev
        .values
        .iter()
        .map(|arg| {
            let v = match &arg.value {
                Some(pb::arg::Value::StringValue(s)) => s.clone(),
                Some(pb::arg::Value::IntValue(n)) => n.to_string(),
                Some(pb::arg::Value::BoolValue(b)) => b.to_string(),
                Some(pb::arg::Value::BytesValue(b)) => format!("{} bytes", b.len()),
                None => "(empty)".into(),
            };
            format!("{}={v}", arg.name)
        })
        .collect();
    if details.is_empty() {
        println!("{}", ev.name);
    } else {
        println!("{} ({})", ev.name, details.join(", "));
    }
}

async fn run_voice_listen(
    _data_dir: &Path,
    surface: &str,
    json_output: bool,
) -> Result<(), String> {
    use tokio::io::{AsyncBufReadExt, BufReader};

    let sock_path = resolve_ipc_socket_paths()
        .map_err(|e| e.to_string())?
        .control;
    let mut client = IpcClient::connect(&sock_path)
        .await
        .map_err(|e| format!("failed to connect to {}: {e}", sock_path.display()))?;

    // 1. Subscribe to voice events on this single connection.
    let sub_resp = client
        .request(make_voice_cmd("voice.subscribe", Vec::new()))
        .await
        .map_err(|e| format!("voice.subscribe failed: {e}"))?;
    if let Some(pb::frame::Body::Error(err)) = sub_resp.body {
        return Err(err.message);
    }

    // 2. Start push-to-talk capture owned by this connection.
    client
        .send_frame(make_voice_cmd(
            "voice.start",
            vec![str_arg("surface_id", surface)],
        ))
        .await
        .map_err(|e| format!("voice.start failed: {e}"))?;

    if !json_output {
        println!("Listening. Press Enter to stop, or Ctrl+C to cancel.");
    }

    let mut stdin_lines = BufReader::new(tokio::io::stdin()).lines();
    let mut stop_sent = false;
    let mut completed = false;
    let mut saw_preview = false;

    loop {
        tokio::select! {
            frame_res = client.next_frame() => {
                let frame = frame_res.map_err(|e| format!("control.sock closed: {e}"))?;
                match frame.body {
                    Some(pb::frame::Body::Event(ev)) => {
                        if ev.name == "voice.preview" {
                            saw_preview = true;
                        }
                        if ev.name == "voice.completed" {
                            completed = true;
                        }
                        print_voice_event(&ev, json_output);
                        if completed {
                            let succeeded = ev.values.iter().any(|a| {
                                a.name == "succeeded"
                                    && matches!(a.value, Some(pb::arg::Value::BoolValue(true)))
                            });
                            if !succeeded && !stop_sent {
                                if !json_output {
                                    println!("Capture timed out.");
                                }
                                break;
                            }
                            if saw_preview || !succeeded {
                                break;
                            }
                        }
                    }
                    Some(pb::frame::Body::Result(res)) => {
                        if stop_sent {
                            let still_processing = res.values.iter().any(|a| {
                                a.name == "processing"
                                    && matches!(a.value, Some(pb::arg::Value::BoolValue(true)))
                            });
                            if !still_processing && !completed {
                                if !json_output {
                                    println!("Capture stopped (no audio/STT backend attached in ofod).");
                                }
                                break;
                            }
                        }
                    }
                    Some(pb::frame::Body::Error(err)) => {
                        if json_output {
                            println!(
                                "{}",
                                serde_json::json!({ "error": err.message })
                            );
                        } else {
                            eprintln!("{}", err.message);
                        }
                        return Err(err.message);
                    }
                    _ => {}
                }
            }
            line_res = stdin_lines.next_line(), if !stop_sent => {
                let _ = line_res;
                stop_sent = true;
                client
                    .send_frame(make_voice_cmd("voice.stop", Vec::new()))
                    .await
                    .map_err(|e| format!("voice.stop failed: {e}"))?;
            }
            sig_res = tokio::signal::ctrl_c() => {
                let _ = sig_res;
                let _ = client.send_frame(make_voice_cmd("voice.cancel", Vec::new())).await;
                if !json_output {
                    println!("Cancelled.");
                }
                break;
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use libofo_node::PeerRecord;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(tag: &str) -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(1);
            let n = SEQ.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("ofo-cli-test-{tag}-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn load_local_directory_detects_controller_only_and_resolves_peer_aliases() {
        let dir = TestDir::new("dir");
        let node = OfoNode::open(&dir.0, NodeMode::Controller).unwrap();
        let peer_id = [42u8; 32];
        node.controller_db()
            .unwrap()
            .upsert_peer(&PeerRecord {
                node_id: peer_id,
                display_id: "OFO-PEER-0001".into(),
                name: "workstation-01".into(),
                static_pubkey: [11u8; 32],
                paired_at_unix_ms: 1_798_156_800_000,
                revoked: false,
                version: String::new(),
                platform: String::new(),
            })
            .unwrap();

        let directory = load_local_directory(&dir.0);
        assert!(directory.self_is_controller_only());
        assert!(directory.resolve(None).is_err());

        let by_name = directory.resolve(Some("workstation-01")).unwrap();
        assert_eq!(by_name.nodes()[0].node_id, peer_id);

        let by_display_id = directory.resolve(Some("OFO-PEER-0001")).unwrap();
        assert_eq!(by_display_id.nodes()[0].node_id, peer_id);

        assert!(directory.resolve(Some("nonexistent")).is_err());
    }

    #[tokio::test]
    async fn doctor_handles_controller_data_dir_with_persisted_port_and_audit() {
        let dir = TestDir::new("doc");
        let node = OfoNode::open(&dir.0, NodeMode::Controller).unwrap();
        node.audit_db()
            .append(
                *node.identity().node_id(),
                "device.battery",
                0,
                [1u8; 32],
                10_000,
            )
            .unwrap();
        PersistedTransportConfig {
            port: 44_444,
            fallback_from: Some(DEFAULT_TCP_PORT),
        }
        .save_atomic(&dir.0)
        .unwrap();

        run_doctor(&dir.0, true).await.unwrap();
        run_doctor(&dir.0, false).await.unwrap();
    }
}
