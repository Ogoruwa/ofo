//! Target TCP port binding (`15615` default + `40000..=60000` collision fallback),
//! `0600` `transport.json` persistence, and sleep-counting per-IP handshake rate limiting.

use std::collections::{HashMap, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::Mutex;

use ofo_proto::DEFAULT_TCP_PORT;
use serde_json::{Value, json};
use socket2::{Domain, Protocol, Socket, Type};
use tokio::net::TcpListener;

use crate::error::NodeError;
use crate::identity::{check_file_mode_0600, ensure_secure_dir};
use crate::runtime::OfoNode;
use crate::transport::error::TransportError;

/// File name under `<data_dir>` storing persisted fallback TCP port metadata (`0600`).
pub const TRANSPORT_CONFIG_NAME: &str = "transport.json";

/// Inclusive lower bound for automatic port fallback when default port `15615` is already bound.
pub const FALLBACK_PORT_MIN: u16 = 40_000;
/// Inclusive upper bound for automatic port fallback.
pub const FALLBACK_PORT_MAX: u16 = 60_000;

/// Maximum time allowed for preamble + Noise handshake completion before dropping a socket.
pub const HANDSHAKE_TIMEOUT_MS: u64 = 5_000;

/// Default sliding window (`10 s`, measured via `CLOCK_BOOTTIME`) for per-IP handshake failure limiting.
pub const DEFAULT_RATE_LIMIT_WINDOW_MS: u64 = 10_000;
/// Default maximum failed handshakes allowed from a single IP inside one window.
pub const DEFAULT_RATE_LIMIT_MAX_FAILURES: usize = 8;

const MAX_TRACKED_IPS: usize = 1_024;

/// Persisted port selection saved in `<data_dir>/transport.json` (`0600`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PersistedTransportConfig {
    pub port: u16,
    pub fallback_from: Option<u16>,
}

impl PersistedTransportConfig {
    /// Loads `<data_dir>/transport.json` if it exists, enforcing `0600` permissions.
    pub fn load(data_dir: &Path) -> Result<Option<Self>, NodeError> {
        let path = data_dir.join(TRANSPORT_CONFIG_NAME);
        if !path.exists() {
            return Ok(None);
        }
        check_file_mode_0600(&path)?;
        let bytes = fs::read(&path)?;
        let val: Value = serde_json::from_slice(&bytes).map_err(|e| {
            NodeError::InvalidArgument(format!("corrupted {}: {e}", path.display()))
        })?;
        let port_u64 = val.get("port").and_then(Value::as_u64).ok_or_else(|| {
            NodeError::InvalidArgument(format!("missing `port` in {}", path.display()))
        })?;
        let port = u16::try_from(port_u64).map_err(|_| {
            NodeError::InvalidArgument(format!("invalid `port` {port_u64} in {}", path.display()))
        })?;
        if port == 0 {
            return Err(NodeError::InvalidArgument(format!(
                "persisted `port` cannot be 0 in {}",
                path.display()
            )));
        }
        let fallback_from = val
            .get("fallback_from")
            .and_then(Value::as_u64)
            .and_then(|v| u16::try_from(v).ok());
        Ok(Some(Self {
            port,
            fallback_from,
        }))
    }

    /// Atomically writes `<data_dir>/transport.json` with `0600` permissions.
    pub fn save_atomic(&self, data_dir: &Path) -> Result<(), NodeError> {
        ensure_secure_dir(data_dir)?;
        let path = data_dir.join(TRANSPORT_CONFIG_NAME);

        let mut nonce = [0u8; 8];
        getrandom::getrandom(&mut nonce)
            .map_err(|e| NodeError::InvalidArgument(format!("CSPRNG failed: {e}")))?;
        let suffix = u64::from_le_bytes(nonce);
        let tmp_path = data_dir.join(format!(".{TRANSPORT_CONFIG_NAME}.tmp.{suffix:016x}"));

        let payload = serde_json::to_vec_pretty(&json!({
            "port": self.port,
            "fallback_from": self.fallback_from,
        }))
        .map_err(|e| NodeError::InvalidArgument(format!("JSON encode failed: {e}")))?;

        let write_res = (|| -> Result<(), NodeError> {
            let mut tmp = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&tmp_path)?;
            tmp.write_all(&payload)?;
            tmp.write_all(b"\n")?;
            tmp.sync_all()?;
            fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600))?;
            fs::rename(&tmp_path, &path)?;
            Ok(())
        })();

        if write_res.is_err() {
            let _ = fs::remove_file(&tmp_path);
        }
        write_res
    }
}

/// Summary of the TCP address bound by a Target listener.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoundPortInfo {
    pub local_addr: SocketAddr,
    pub requested_port: u16,
    pub used_fallback: bool,
}

async fn bind_tcp_socket(bind_ip: IpAddr, port: u16) -> io::Result<TcpListener> {
    let addr = SocketAddr::new(bind_ip, port);
    if bind_ip.is_ipv6() && bind_ip.is_unspecified() {
        let try_v6 = || -> io::Result<TcpListener> {
            let sock = Socket::new(Domain::IPV6, Type::STREAM, Some(Protocol::TCP))?;
            // Accept both IPv6 and IPv4 connections on the same socket across Linux, Android,
            // macOS, iOS, and Windows.
            let _ = sock.set_only_v6(false);
            #[cfg(unix)]
            let _ = sock.set_reuse_address(true);
            sock.set_nonblocking(true)?;
            sock.bind(&addr.into())?;
            sock.listen(1024)?;
            TcpListener::from_std(sock.into())
        };
        match try_v6() {
            Ok(listener) => return Ok(listener),
            // Fall back to IPv4-only if the host kernel has IPv6 disabled.
            Err(err) if err.kind() != io::ErrorKind::AddrInUse => {
                return TcpListener::bind((IpAddr::V4(Ipv4Addr::UNSPECIFIED), port)).await;
            }
            Err(err) => return Err(err),
        }
    }
    TcpListener::bind(addr).await
}

/// Binds a Target TCP listener enforcing strict role gating, predictable default port `15615`
/// (or persisted config port), and automatic `40000..=60000` fallback on `EADDRINUSE`.
///
/// Passing `preferred_port = Some(0)` binds an OS-assigned ephemeral port for tests without
/// overwriting `<data_dir>/transport.json`.
pub async fn bind_target_tcp_listener(
    node: &OfoNode,
    bind_ip: IpAddr,
    preferred_port: Option<u16>,
) -> Result<(TcpListener, BoundPortInfo), TransportError> {
    if !node.can_bind_target_listener() {
        return Err(TransportError::RoleDenied(
            "This node is running in controller-only mode and must not bind a TCP listening port."
                .into(),
        ));
    }

    if preferred_port == Some(0) {
        let listener = bind_tcp_socket(bind_ip, 0).await?;
        let local_addr = listener.local_addr()?;
        return Ok((
            listener,
            BoundPortInfo {
                local_addr,
                requested_port: 0,
                used_fallback: false,
            },
        ));
    }

    let persisted = PersistedTransportConfig::load(node.data_dir())?;
    let primary_port = preferred_port
        .or_else(|| persisted.map(|c| c.port))
        .unwrap_or(DEFAULT_TCP_PORT);

    match bind_tcp_socket(bind_ip, primary_port).await {
        Ok(listener) => {
            let local_addr = listener.local_addr()?;
            Ok((
                listener,
                BoundPortInfo {
                    local_addr,
                    requested_port: primary_port,
                    used_fallback: false,
                },
            ))
        }
        Err(err) if err.kind() == io::ErrorKind::AddrInUse => {
            let span = u32::from(FALLBACK_PORT_MAX - FALLBACK_PORT_MIN) + 1;
            let mut seed = [0u8; 4];
            getrandom::getrandom(&mut seed).map_err(|e| {
                NodeError::InvalidArgument(format!("CSPRNG failed during port fallback: {e}"))
            })?;
            let start_offset = u32::from_le_bytes(seed) % span;

            for i in 0..span {
                let candidate = FALLBACK_PORT_MIN + ((start_offset + i) % span) as u16;
                if candidate == primary_port {
                    continue;
                }
                match bind_tcp_socket(bind_ip, candidate).await {
                    Ok(listener) => {
                        let local_addr = listener.local_addr()?;
                        let cfg = PersistedTransportConfig {
                            port: local_addr.port(),
                            fallback_from: Some(primary_port),
                        };
                        cfg.save_atomic(node.data_dir())?;
                        return Ok((
                            listener,
                            BoundPortInfo {
                                local_addr,
                                requested_port: primary_port,
                                used_fallback: true,
                            },
                        ));
                    }
                    Err(e) if e.kind() == io::ErrorKind::AddrInUse => continue,
                    Err(e) => return Err(TransportError::Io(e)),
                }
            }

            Err(TransportError::Io(io::Error::new(
                io::ErrorKind::AddrInUse,
                format!(
                    "port {primary_port} is in use and no free fallback port was available in {FALLBACK_PORT_MIN}..={FALLBACK_PORT_MAX}"
                ),
            )))
        }
        Err(err) => Err(TransportError::Io(err)),
    }
}

/// Sliding-window per-source-IP failed handshake rate limiter measured with `CLOCK_BOOTTIME`.
#[derive(Debug)]
pub struct IpHandshakeRateLimiter {
    window_ms: u64,
    max_failures: usize,
    failures: Mutex<HashMap<IpAddr, VecDeque<u64>>>,
}

impl Default for IpHandshakeRateLimiter {
    fn default() -> Self {
        Self::new(
            DEFAULT_RATE_LIMIT_WINDOW_MS,
            DEFAULT_RATE_LIMIT_MAX_FAILURES,
        )
    }
}

impl IpHandshakeRateLimiter {
    pub fn new(window_ms: u64, max_failures: usize) -> Self {
        Self {
            window_ms: window_ms.max(1),
            max_failures: max_failures.max(1),
            failures: Mutex::new(HashMap::new()),
        }
    }

    /// Returns `true` if `ip` has reached or exceeded `max_failures` inside the active window.
    pub fn is_blocked(&self, ip: IpAddr, now_boottime_ms: u64) -> bool {
        let mut map = self.failures.lock().expect("rate limiter mutex poisoned");
        let Some(q) = map.get_mut(&ip) else {
            return false;
        };
        while let Some(&front) = q.front() {
            if now_boottime_ms.saturating_sub(front) > self.window_ms {
                q.pop_front();
            } else {
                break;
            }
        }
        let blocked = q.len() >= self.max_failures;
        if q.is_empty() {
            map.remove(&ip);
        }
        blocked
    }

    /// Records a failed or replayed handshake attempt from `ip`.
    pub fn record_failure(&self, ip: IpAddr, now_boottime_ms: u64) {
        let mut map = self.failures.lock().expect("rate limiter mutex poisoned");
        if map.len() >= MAX_TRACKED_IPS && !map.contains_key(&ip) {
            let window_ms = self.window_ms;
            map.retain(|_, q| {
                q.back()
                    .is_some_and(|&last| now_boottime_ms.saturating_sub(last) <= window_ms)
            });
            if map.len() >= MAX_TRACKED_IPS
                && let Some(evict_ip) = map.keys().next().copied()
            {
                map.remove(&evict_ip);
            }
        }

        let q = map.entry(ip).or_default();
        while let Some(&front) = q.front() {
            if now_boottime_ms.saturating_sub(front) > self.window_ms {
                q.pop_front();
            } else {
                break;
            }
        }
        q.push_back(now_boottime_ms);
    }
}
