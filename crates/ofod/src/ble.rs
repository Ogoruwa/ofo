//! Optional BlueZ BLE discovery-only scanner and advertiser for Linux `ofod`.
//!
//! Uses deterministic service UUID `4ea31a4e-70b1-4371-8eb0-2b2e7de9d456`
//! (see `docs/wire-protocol.md`). BLE is strictly a discovery hint feeding
//! `WarmDiscoveryCache`; Noise over TCP remains the authenticated transport.

use std::collections::BTreeMap;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::Arc;

use bluer::adv::Advertisement;
use bluer::{AdapterEvent, Uuid};
use futures_util::StreamExt;
use libofo_node::{DiscoveredEndpoint, WarmDiscoveryCache, resolve_advertisable_lan_addrs};
use tokio::sync::watch;

/// Deterministic v4-format UUID derived from `SHA-256("ọfọ._ofo._tcp.local.")[:16]`.
pub const OFO_BLE_SERVICE_UUID_STR: &str = "4ea31a4e-70b1-4371-8eb0-2b2e7de9d456";

/// Fixed 7-byte BLE `service_data` hint format:
/// `header(1) || ipv4(4) || port_be(2)` (28 / 31 legacy BLE bytes with Flags + 128-bit UUID).
/// Low nibble of `header` is version (`0x01`); high nibble is reserved for flags.
const HINT_V1: u8 = 0x01;
const HINT_V1_LEN: usize = 7;

fn service_uuid() -> Uuid {
    OFO_BLE_SERVICE_UUID_STR
        .parse()
        .expect("pinned OFO_BLE_SERVICE_UUID_STR must be a valid UUID")
}

/// Decodes an untrusted 7-byte binary BLE hint into a TCP candidate endpoint.
/// Label and pairing state are intentionally omitted from BLE broadcasts and fetched
/// only after the Noise handshake authenticates the peer.
fn parse_hint(bytes: &[u8]) -> Option<DiscoveredEndpoint> {
    if bytes.len() != HINT_V1_LEN || (bytes[0] & 0x0f) != HINT_V1 {
        return None;
    }
    let ip = Ipv4Addr::new(bytes[1], bytes[2], bytes[3], bytes[4]);
    let port = u16::from_be_bytes([bytes[5], bytes[6]]);
    if port == 0 {
        return None;
    }
    Some(DiscoveredEndpoint {
        addr: SocketAddr::V4(SocketAddrV4::new(ip, port)),
        ephemeral_label: String::new(),
        pairing_open: false,
        discovery_tag: None,
    })
}

fn encode_hint(addr: SocketAddrV4) -> [u8; HINT_V1_LEN] {
    let mut out = [0u8; HINT_V1_LEN];
    out[0] = HINT_V1; // high nibble: flags, low nibble: version
    out[1..5].copy_from_slice(&addr.ip().octets());
    out[5..7].copy_from_slice(&addr.port().to_be_bytes());
    out
}

/// Spawns a best-effort BlueZ scanner feeding `WarmDiscoveryCache` until `shutdown` fires.
pub fn spawn_ble_scanner(cache: Arc<WarmDiscoveryCache>, mut shutdown: watch::Receiver<bool>) {
    tokio::spawn(async move {
        let session = match bluer::Session::new().await {
            Ok(s) => s,
            Err(err) => {
                eprintln!("ofod ble: BlueZ session unavailable ({err}); skipping BLE scan.");
                return;
            }
        };
        let adapter = match session.default_adapter().await {
            Ok(a) => a,
            Err(err) => {
                eprintln!("ofod ble: no default Bluetooth adapter ({err}); skipping BLE scan.");
                return;
            }
        };
        let _ = adapter.set_powered(true).await;

        let mut events = match adapter.discover_devices().await {
            Ok(stream) => stream,
            Err(err) => {
                eprintln!("ofod ble: failed to start BLE discovery ({err}).");
                return;
            }
        };

        let uuid = service_uuid();
        loop {
            tokio::select! {
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
                maybe_event = events.next() => {
                    let Some(event) = maybe_event else {
                        break;
                    };
                    let AdapterEvent::DeviceAdded(addr) = event else {
                        continue;
                    };
                    let Ok(device) = adapter.device(addr) else {
                        continue;
                    };
                    let Ok(Some(data_map)) = device.service_data().await else {
                        continue;
                    };
                    if let Some(bytes) = data_map.get(&uuid)
                        && let Some(endpoint) = parse_hint(bytes)
                    {
                        cache.upsert_candidate(endpoint);
                    }
                }
            }
        }
    });
}

/// Spawns a best-effort BlueZ peripheral advertisement until `shutdown` fires.
///
/// Only `service_data` (7-byte IPv4 + port binary hint) and AD flags (`discoverable`) are
/// included so the packet stays at 28 / 31 legacy BLE bytes. `service_uuids`, `local_name`,
/// and TX power are intentionally omitted. IPv6 addresses are skipped because they do not fit.
pub fn spawn_ble_advertiser(addr: SocketAddr, mut shutdown: watch::Receiver<bool>) {
    let Some(v4_addr) =
        resolve_advertisable_lan_addrs(addr)
            .into_iter()
            .find_map(|cand| match cand {
                SocketAddr::V4(v4) if !v4.ip().is_loopback() && !v4.ip().is_unspecified() => {
                    Some(v4)
                }
                _ => None,
            })
    else {
        eprintln!("ofod ble: no non-loopback IPv4 LAN address for {addr}; skipping BLE advertise.");
        return;
    };
    tokio::spawn(async move {
        let session = match bluer::Session::new().await {
            Ok(s) => s,
            Err(err) => {
                eprintln!("ofod ble: BlueZ session unavailable ({err}); skipping BLE advertise.");
                return;
            }
        };
        let adapter = match session.default_adapter().await {
            Ok(a) => a,
            Err(err) => {
                eprintln!(
                    "ofod ble: no default Bluetooth adapter ({err}); skipping BLE advertise."
                );
                return;
            }
        };
        let _ = adapter.set_powered(true).await;

        let uuid = service_uuid();
        let mut service_data = BTreeMap::new();
        service_data.insert(uuid, encode_hint(v4_addr).to_vec());

        let adv = Advertisement {
            service_data,
            discoverable: Some(true),
            ..Default::default()
        };

        let handle = match adapter.advertise(adv).await {
            Ok(h) => h,
            Err(err) => {
                eprintln!("ofod ble: failed to start BLE advertising ({err}).");
                return;
            }
        };

        let _ = shutdown.changed().await;
        drop(handle);
    });
}
