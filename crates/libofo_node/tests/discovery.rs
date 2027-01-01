use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::Duration;

use data_encoding::HEXLOWER;
use libofo_node::{
    ADMIN_SOCK_NAME, AdminServer, ClockSource, ControllerSessionConfig,
    DEFAULT_NEGATIVE_CACHE_TTL_MS, DiscoveredEndpoint, DiscoveryObserver, DiscoveryStatus,
    EphemeralMdnsIdentity, HappyEyeballsConfig, IpcClient, ManualClockSource, MdnsAdvertiser,
    MdnsBrowser, NegativeEndpointCache, NodeError, NodeMode, OFO_MDNS_SERVICE_TYPE, OfoNode,
    OfoNodeRuntime, PairedControllerRecord, PeerRecord, TargetTcpListener, TransportError,
    Visibility, WarmDiscoveryCache, admin_ops, boottime_now_ms, build_admin_frame,
    build_txt_properties, build_txt_properties_with_tag, canonicalize_ephemeral_label,
    connect_ik_happy_eyeballs, derive_discovery_tag, is_local_or_private_ip,
    open_session_happy_eyeballs, parse_discovery_tag_hex,
};
use ofo_proto::pb;
use tempfile::TempDir;
use tokio::io::copy_bidirectional;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::time::sleep;

fn secure_temp_dir() -> TempDir {
    let dir = TempDir::new().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    dir
}

fn pair_nodes(controller: &OfoNode, target: &OfoNode) {
    let c_id = controller.identity();
    let t_id = target.identity();

    controller
        .controller_db()
        .unwrap()
        .upsert_peer(&PeerRecord {
            node_id: *t_id.node_id(),
            display_id: t_id.display_id().to_owned(),
            name: "office-target".into(),
            static_pubkey: *t_id.public_key(),
            paired_at_unix_ms: 1_798_156_800_000,
            revoked: false,
            version: String::new(),
            platform: String::new(),
        })
        .unwrap();

    target
        .target_db()
        .unwrap()
        .upsert_paired_controller(&PairedControllerRecord {
            controller_node_id: *c_id.node_id(),
            display_id: c_id.display_id().to_owned(),
            name: "phone-controller".into(),
            static_pubkey: *c_id.public_key(),
            paired_at_unix_ms: 1_798_156_800_000,
            revoked: false,
            version: String::new(),
            platform: String::new(),
        })
        .unwrap();
}

async fn spawn_delayed_forwarder(
    upstream: SocketAddr,
    delay: Duration,
    mut shutdown: watch::Receiver<bool>,
) -> SocketAddr {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let front_addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
                accept_res = listener.accept() => {
                    let Ok((mut inbound, _)) = accept_res else { break; };
                    tokio::spawn(async move {
                        sleep(delay).await;
                        if let Ok(mut outbound) = TcpStream::connect(upstream).await {
                            let _ = copy_bidirectional(&mut inbound, &mut outbound).await;
                        }
                    });
                }
            }
        }
    });
    front_addr
}

async fn spawn_blackhole_listener(mut shutdown: watch::Receiver<bool>) -> SocketAddr {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let mut held = Vec::new();
        loop {
            tokio::select! {
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
                accept_res = listener.accept() => {
                    if let Ok((stream, _)) = accept_res {
                        held.push(stream);
                    } else {
                        break;
                    }
                }
            }
        }
    });
    addr
}

#[tokio::test]
async fn privacy_invariants_and_role_and_visibility_gating() {
    let ctrl_dir = secure_temp_dir();
    let ctrl_node = OfoNode::open(ctrl_dir.path(), NodeMode::Controller).unwrap();

    // Controller-only Node must never advertise on mDNS.
    let err = MdnsAdvertiser::new(&ctrl_node, 15_615, Visibility::Discoverable).unwrap_err();
    assert!(matches!(err, TransportError::RoleDenied(_)));

    // Target-only Node must never browse as a Controller.
    let tgt_dir = secure_temp_dir();
    let tgt_node = OfoNode::open(tgt_dir.path(), NodeMode::Target).unwrap();
    let (_shut_tx, shut_rx) = watch::channel(false);
    let cache = Arc::new(WarmDiscoveryCache::new());
    let browse_err = MdnsBrowser::start(&tgt_node, cache, shut_rx).unwrap_err();
    assert!(matches!(browse_err, TransportError::RoleDenied(_)));

    // Ephemeral identity invariants: independent random instance & SRV host, zero static leakage.
    let id = EphemeralMdnsIdentity::generate().unwrap();
    assert!(id.instance_label.starts_with("ofo-"));
    assert!(id.srv_hostname.starts_with("ofo-"));
    assert!(id.srv_hostname.ends_with(".local."));
    assert_ne!(
        id.instance_label,
        id.srv_hostname.trim_end_matches(".local.")
    );
    assert!(id.fullname().ends_with(OFO_MDNS_SERVICE_TYPE));

    let txt_target_closed = build_txt_properties(NodeMode::Target, false);
    assert_eq!(
        txt_target_closed,
        vec![("v", "1"), ("roles", "target"), ("pair", "0")]
    );
    let txt_dual_open = build_txt_properties(NodeMode::Dual, true);
    assert_eq!(
        txt_dual_open,
        vec![("v", "1"), ("roles", "dual"), ("pair", "1")]
    );

    let adv = MdnsAdvertiser::new(&tgt_node, 45_123, Visibility::Discoverable).unwrap();
    assert!(adv.is_advertising());
    let inst1 = adv.advertised_instance().unwrap();
    let host1 = adv.advertised_hostname().unwrap();
    assert!(inst1.starts_with("ofo-"));
    assert!(host1.starts_with("ofo-") && host1.ends_with(".local."));

    let tgt_display_id = tgt_node.identity().display_id().to_ascii_lowercase();
    let tgt_hex_id = HEXLOWER.encode(tgt_node.identity().node_id());
    assert!(!inst1.to_ascii_lowercase().contains(&tgt_display_id));
    assert!(!host1.to_ascii_lowercase().contains(&tgt_display_id));
    assert!(!inst1.to_ascii_lowercase().contains(&tgt_hex_id));
    assert!(!host1.to_ascii_lowercase().contains(&tgt_hex_id));

    // Toggle pairing flag while Discoverable.
    adv.set_pairing_open(true).unwrap();
    assert!(adv.pairing_open());
    adv.set_pairing_open(false).unwrap();
    assert!(!adv.pairing_open());

    // Visibility::Hidden stops advertising completely; returning to Discoverable rotates identity.
    adv.set_visibility(Visibility::Hidden).unwrap();
    assert!(!adv.is_advertising());
    assert_eq!(adv.advertised_instance(), None);
    assert_eq!(adv.advertised_hostname(), None);

    adv.set_visibility(Visibility::Discoverable).unwrap();
    assert!(adv.is_advertising());
    let inst2 = adv.advertised_instance().unwrap();
    let host2 = adv.advertised_hostname().unwrap();
    assert_ne!(inst1, inst2);
    assert_ne!(host1, host2);
}

#[tokio::test]
async fn happy_eyeballs_preserves_waking_cached_ip_past_head_start() {
    let ctrl_dir = secure_temp_dir();
    let real_dir = secure_temp_dir();
    let imposter_dir = secure_temp_dir();

    let ctrl_node = Arc::new(OfoNode::open(ctrl_dir.path(), NodeMode::Controller).unwrap());
    let real_node = Arc::new(OfoNode::open(real_dir.path(), NodeMode::Target).unwrap());
    let imposter_node = Arc::new(OfoNode::open(imposter_dir.path(), NodeMode::Target).unwrap());

    pair_nodes(&ctrl_node, &real_node);

    let (shut_tx, shut_rx) = watch::channel(false);

    let real_rt = Arc::new(OfoNodeRuntime::new(Arc::clone(&real_node)));
    let real_listener = TargetTcpListener::bind(real_rt, IpAddr::V4(Ipv4Addr::LOCALHOST), Some(0))
        .await
        .unwrap();
    let real_addr = real_listener.local_addr();
    let real_task = tokio::spawn(real_listener.serve(shut_rx.clone()));

    let imposter_rt = Arc::new(OfoNodeRuntime::new(Arc::clone(&imposter_node)));
    let imposter_listener =
        TargetTcpListener::bind(imposter_rt, IpAddr::V4(Ipv4Addr::LOCALHOST), Some(0))
            .await
            .unwrap();
    let imposter_addr = imposter_listener.local_addr();
    let imposter_task = tokio::spawn(imposter_listener.serve(shut_rx.clone()));

    // Cached IP delays 320 ms (past 150 ms head start) to simulate Wi-Fi power-save wake-up.
    let waking_addr =
        spawn_delayed_forwarder(real_addr, Duration::from_millis(320), shut_rx.clone()).await;

    ctrl_node
        .controller_db()
        .unwrap()
        .record_authenticated_endpoint(
            real_node.identity().node_id(),
            &waking_addr.to_string(),
            boottime_now_ms().saturating_sub(5_000),
        )
        .unwrap();

    let warm_cache = WarmDiscoveryCache::new();
    warm_cache.upsert_candidate(DiscoveredEndpoint {
        addr: imposter_addr,
        ephemeral_label: "ofo-imposter01".into(),
        pairing_open: false,
        discovery_tag: None,
    });

    let negative_cache = NegativeEndpointCache::default();
    let config = HappyEyeballsConfig {
        cached_head_start_ms: 150,
        max_concurrent_probes: 8,
        probe_timeout_ms: 500,
        total_budget_ms: 1_200,
    };

    let session = connect_ik_happy_eyeballs(
        &ctrl_node,
        real_node.identity().node_id(),
        &warm_cache,
        &negative_cache,
        config,
    )
    .await
    .expect("waking cached IP should still win without being aborted at head start");

    assert_eq!(session.remote_addr(), waking_addr);
    assert_eq!(session.peer_node_id(), real_node.identity().node_id());
    assert!(negative_cache.is_blocked(
        real_node.identity().node_id(),
        imposter_addr.ip(),
        imposter_addr.port(),
        "ofo-imposter01"
    ));

    drop(session);
    let _ = shut_tx.send(true);
    let _ = real_task.await;
    let _ = imposter_task.await;
}

#[tokio::test]
async fn happy_eyeballs_fails_over_to_warm_mdns_updates_endpoint_and_negatively_caches_imposters() {
    let ctrl_dir = secure_temp_dir();
    let imp1_dir = secure_temp_dir();
    let imp2_dir = secure_temp_dir();
    let real_dir = secure_temp_dir();

    let ctrl_node = Arc::new(OfoNode::open(ctrl_dir.path(), NodeMode::Controller).unwrap());
    let imp1_node = Arc::new(OfoNode::open(imp1_dir.path(), NodeMode::Target).unwrap());
    let imp2_node = Arc::new(OfoNode::open(imp2_dir.path(), NodeMode::Target).unwrap());
    let real_node = Arc::new(OfoNode::open(real_dir.path(), NodeMode::Target).unwrap());

    pair_nodes(&ctrl_node, &real_node);

    let (shut_tx, shut_rx) = watch::channel(false);

    // Dead/blackholed cached endpoint that accepts TCP and never responds.
    let dead_addr = spawn_blackhole_listener(shut_rx.clone()).await;
    ctrl_node
        .controller_db()
        .unwrap()
        .record_authenticated_endpoint(
            real_node.identity().node_id(),
            &dead_addr.to_string(),
            boottime_now_ms().saturating_sub(10_000),
        )
        .unwrap();

    // Two unpaired imposters on different ephemeral ports.
    let imp1_rt = Arc::new(OfoNodeRuntime::new(Arc::clone(&imp1_node)));
    let imp1_listener = TargetTcpListener::bind(imp1_rt, IpAddr::V4(Ipv4Addr::LOCALHOST), Some(0))
        .await
        .unwrap();
    let imp1_addr = imp1_listener.local_addr();
    let imp1_task = tokio::spawn(imp1_listener.serve(shut_rx.clone()));

    let imp2_rt = Arc::new(OfoNodeRuntime::new(Arc::clone(&imp2_node)));
    let imp2_listener = TargetTcpListener::bind(imp2_rt, IpAddr::V4(Ipv4Addr::LOCALHOST), Some(0))
        .await
        .unwrap();
    let imp2_addr = imp2_listener.local_addr();
    let imp2_task = tokio::spawn(imp2_listener.serve(shut_rx.clone()));

    // Real Target on a new ephemeral port (40 ms delay ensures both imposters reject first).
    let real_rt = Arc::new(OfoNodeRuntime::new(Arc::clone(&real_node)));
    let real_listener = TargetTcpListener::bind(real_rt, IpAddr::V4(Ipv4Addr::LOCALHOST), Some(0))
        .await
        .unwrap();
    let real_upstream = real_listener.local_addr();
    let real_task = tokio::spawn(real_listener.serve(shut_rx.clone()));
    let real_addr =
        spawn_delayed_forwarder(real_upstream, Duration::from_millis(40), shut_rx.clone()).await;

    let warm_cache = WarmDiscoveryCache::new();
    warm_cache.upsert_candidate(DiscoveredEndpoint {
        addr: imp1_addr,
        ephemeral_label: "ofo-imp0000000000001".into(),
        pairing_open: false,
        discovery_tag: None,
    });
    warm_cache.upsert_candidate(DiscoveredEndpoint {
        addr: imp2_addr,
        ephemeral_label: "ofo-imp0000000000002".into(),
        pairing_open: false,
        discovery_tag: None,
    });
    warm_cache.upsert_candidate(DiscoveredEndpoint {
        addr: real_addr,
        ephemeral_label: "ofo-real000000000001".into(),
        pairing_open: false,
        discovery_tag: None,
    });

    let manual_clock = Arc::new(ManualClockSource::new(100_000));
    let negative_cache = NegativeEndpointCache::new(
        Arc::clone(&manual_clock) as Arc<dyn ClockSource>,
        DEFAULT_NEGATIVE_CACHE_TTL_MS,
    );

    let config = HappyEyeballsConfig {
        cached_head_start_ms: 150,
        max_concurrent_probes: 8,
        probe_timeout_ms: 500,
        total_budget_ms: 1_200,
    };

    let (session, manifest) = open_session_happy_eyeballs(
        &ctrl_node,
        real_node.identity().node_id(),
        &warm_cache,
        &negative_cache,
        config,
        None,
        ControllerSessionConfig::default(),
        Arc::clone(&manual_clock) as Arc<dyn ClockSource>,
    )
    .await
    .expect("Happy-Eyeballs should fail over to the real Target via warm mDNS");

    assert_eq!(session.ik_session().remote_addr(), real_addr);
    assert_eq!(
        session.ik_session().peer_node_id(),
        real_node.identity().node_id()
    );
    assert!(manifest.is_some());

    // controller.db now lists the real Target's new IP:port at the top and preserves history without imposters.
    let endpoints = ctrl_node
        .controller_db()
        .unwrap()
        .list_endpoints(real_node.identity().node_id())
        .unwrap();
    assert_eq!(endpoints.len(), 2);
    assert_eq!(endpoints[0].addr, real_addr.to_string());
    assert_eq!(endpoints[1].addr, dead_addr.to_string());

    // Both imposters are negatively cached at +30_000 ms, bypassed on ephemeral_label rotation,
    // and expire after +61_000 ms total.
    manual_clock.advance(30_000);
    let real_id = real_node.identity().node_id();
    let other_id = [0xEEu8; 32];
    assert!(negative_cache.is_blocked(
        real_id,
        imp1_addr.ip(),
        imp1_addr.port(),
        "ofo-imp0000000000001"
    ));
    assert!(negative_cache.is_blocked(
        real_id,
        imp2_addr.ip(),
        imp2_addr.port(),
        "ofo-imp0000000000002"
    ));
    assert!(!negative_cache.is_blocked(
        real_id,
        real_addr.ip(),
        real_addr.port(),
        "ofo-real000000000001"
    ));

    // Negative cache entries are scoped per peer_node_id so probing Peer Y while looking for Peer X
    // never blocks Peer Y's own endpoint.
    assert!(!negative_cache.is_blocked(
        &other_id,
        imp1_addr.ip(),
        imp1_addr.port(),
        "ofo-imp0000000000001"
    ));

    // Ephemeral label rotation immediately bypasses the old negative entry.
    assert!(!negative_cache.is_blocked(
        real_id,
        imp1_addr.ip(),
        imp1_addr.port(),
        "ofo-imp-rotated-999"
    ));

    // Advancing past the 60 s sleep-counting TTL (+31_000 ms -> +61_000 ms total) expires both entries.
    manual_clock.advance(31_000);
    assert!(!negative_cache.is_blocked(
        real_id,
        imp1_addr.ip(),
        imp1_addr.port(),
        "ofo-imp0000000000001"
    ));
    assert!(!negative_cache.is_blocked(
        real_id,
        imp2_addr.ip(),
        imp2_addr.port(),
        "ofo-imp0000000000002"
    ));
    assert!(negative_cache.is_empty());

    drop(session);
    let _ = shut_tx.send(true);
    let _ = imp1_task.await;
    let _ = imp2_task.await;
    let _ = real_task.await;
}

#[test]
fn negative_cache_enforces_bounded_capacity() {
    let clock = Arc::new(ManualClockSource::new(1_000));
    let cache = NegativeEndpointCache::new(Arc::clone(&clock) as Arc<dyn ClockSource>, 60_000)
        .with_max_entries(2);

    let ip = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let peer = [0x11u8; 32];
    cache.record_failure(&peer, ip, 15_001, "ofo-1");
    clock.advance(10);
    cache.record_failure(&peer, ip, 15_002, "ofo-2");
    clock.advance(10);
    cache.record_failure(&peer, ip, 15_003, "ofo-3");

    assert_eq!(cache.len(), 2);
    assert!(!cache.is_blocked(&peer, ip, 15_001, "ofo-1"));
    assert!(cache.is_blocked(&peer, ip, 15_002, "ofo-2"));
    assert!(cache.is_blocked(&peer, ip, 15_003, "ofo-3"));

    // Public WAN addresses must never be accepted into WarmDiscoveryCache.
    let wan_ip = IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8));
    assert!(!is_local_or_private_ip(wan_ip));
    assert!(is_local_or_private_ip(IpAddr::V4(Ipv4Addr::new(
        192, 168, 1, 25
    ))));
    let warm = WarmDiscoveryCache::new();
    warm.upsert_candidate(DiscoveredEndpoint {
        addr: SocketAddr::new(wan_ip, 15_615),
        ephemeral_label: "ofo-wan000000000001".into(),
        pairing_open: false,
        discovery_tag: None,
    });
    assert!(warm.candidates().is_empty());
}

#[tokio::test]
async fn admin_visibility_toggle_updates_advertiser_and_status() {
    struct TestObserver {
        port: u16,
        adv: Arc<MdnsAdvertiser>,
    }
    impl DiscoveryObserver for TestObserver {
        fn on_visibility_changed(&self, visibility: Visibility) -> Result<(), NodeError> {
            self.adv
                .set_visibility(visibility)
                .map_err(|e| NodeError::Ipc(e.to_string()))
        }
        fn discovery_status(&self) -> DiscoveryStatus {
            DiscoveryStatus {
                listening_port: Some(self.port),
                advertised_hostname: self.adv.advertised_hostname(),
            }
        }
    }

    let dir = secure_temp_dir();
    let node = Arc::new(OfoNode::open(dir.path(), NodeMode::Dual).unwrap());
    let adv = Arc::new(MdnsAdvertiser::new(&node, 49_200, Visibility::Discoverable).unwrap());
    let host1 = adv.advertised_hostname().unwrap();

    let observer = Arc::new(TestObserver {
        port: 49_200,
        adv: Arc::clone(&adv),
    });
    let rt: Arc<dyn libofo_node::NodeRuntime> = Arc::new(
        OfoNodeRuntime::builder(Arc::clone(&node))
            .with_discovery_observer(observer)
            .with_local_auth(Arc::new(libofo_node::SameUidLocalAuth))
            .build(),
    );

    let admin_path = dir.path().join(ADMIN_SOCK_NAME);
    let admin = AdminServer::bind(&admin_path, Arc::clone(&rt)).unwrap();
    let (shut_tx, shut_rx) = watch::channel(false);
    let admin_task = tokio::spawn(admin.serve(shut_rx));

    let mut client = IpcClient::connect(&admin_path).await.unwrap();
    let status1 = client
        .request(build_admin_frame(admin_ops::STATUS, Vec::new()))
        .await
        .unwrap();
    let Some(pb::frame::Body::Result(res1)) = status1.body else {
        panic!("expected Result from admin.status");
    };
    let port_val = res1
        .values
        .iter()
        .find(|a| a.name == "listening_port")
        .and_then(|a| match a.value {
            Some(pb::arg::Value::IntValue(v)) => Some(v),
            _ => None,
        });
    let host_val = res1
        .values
        .iter()
        .find(|a| a.name == "advertised_hostname")
        .and_then(|a| match &a.value {
            Some(pb::arg::Value::StringValue(s)) => Some(s.clone()),
            _ => None,
        });
    assert_eq!(port_val, Some(49_200));
    assert_eq!(host_val.as_deref(), Some(host1.as_str()));

    // Flip visibility to hidden via admin.visibility.set and confirm advertiser stops immediately.
    let set_hidden = client
        .request(build_admin_frame(
            admin_ops::VISIBILITY_SET,
            vec![pb::Arg {
                name: "visibility".into(),
                value: Some(pb::arg::Value::StringValue("hidden".into())),
            }],
        ))
        .await
        .unwrap();
    assert!(matches!(set_hidden.body, Some(pb::frame::Body::Result(_))));
    assert!(!adv.is_advertising());

    let status2 = client
        .request(build_admin_frame(admin_ops::STATUS, Vec::new()))
        .await
        .unwrap();
    let Some(pb::frame::Body::Result(res2)) = status2.body else {
        panic!("expected Result from admin.status");
    };
    assert!(
        !res2.values.iter().any(|a| a.name == "advertised_hostname"),
        "hidden target must not report an advertised hostname"
    );

    // Flip back to discoverable and verify rotated ephemeral hostname.
    let set_disc = client
        .request(build_admin_frame(
            admin_ops::VISIBILITY_SET,
            vec![pb::Arg {
                name: "visibility".into(),
                value: Some(pb::arg::Value::StringValue("discoverable".into())),
            }],
        ))
        .await
        .unwrap();
    assert!(matches!(set_disc.body, Some(pb::frame::Body::Result(_))));
    let host2 = adv.advertised_hostname().unwrap();
    assert_ne!(host1, host2);

    drop(client);
    let _ = shut_tx.send(true);
    let _ = admin_task.await;
}

#[test]
fn ipv6_local_and_mapped_validation_and_scope_expansion() {
    use libofo_node::transport::{expand_link_local_scope_ids, is_local_or_private_ip};
    use std::net::{Ipv6Addr, SocketAddr, SocketAddrV6};

    // Allowed local/LAN IPv6 & IPv4-mapped IPv4 addresses.
    assert!(is_local_or_private_ip(IpAddr::V6(Ipv6Addr::LOCALHOST)));
    assert!(is_local_or_private_ip("fe80::1".parse::<IpAddr>().unwrap()));
    assert!(is_local_or_private_ip(
        "fd12:3456:789a::1".parse::<IpAddr>().unwrap()
    ));
    assert!(is_local_or_private_ip(
        "::ffff:192.168.1.10".parse::<IpAddr>().unwrap()
    ));
    assert!(is_local_or_private_ip(
        "::ffff:127.0.0.1".parse::<IpAddr>().unwrap()
    ));

    // Rejected public/WAN IPv6 & IPv4-mapped public IPv4 addresses.
    assert!(!is_local_or_private_ip(
        "2001:4860:4860::8888".parse::<IpAddr>().unwrap()
    ));
    assert!(!is_local_or_private_ip(
        "::ffff:8.8.8.8".parse::<IpAddr>().unwrap()
    ));
    assert!(!is_local_or_private_ip(IpAddr::V6(Ipv6Addr::UNSPECIFIED)));

    // Already-scoped link-local and non-link-local addresses are untouched.
    let scoped = SocketAddr::V6(SocketAddrV6::new("fe80::1".parse().unwrap(), 15615, 0, 2));
    assert_eq!(expand_link_local_scope_ids(scoped), vec![scoped]);
    let ula = "fd12::1:15615".parse::<SocketAddr>().ok();
    if let Some(addr) = ula {
        assert_eq!(expand_link_local_scope_ids(addr), vec![addr]);
    }
    let v4 = "192.168.1.10:15615".parse::<SocketAddr>().unwrap();
    assert_eq!(expand_link_local_scope_ids(v4), vec![v4]);
}

#[test]
fn discovery_tag_canonicalization_and_lenient_hex_parsing() {
    let key = [0x88u8; 32];
    let t1 = derive_discovery_tag(&key, "ofo-0123456789abcdef");
    let t2 = derive_discovery_tag(&key, "  OFO-0123456789ABCDEF  ");
    let t3 = derive_discovery_tag(&key, "OFO-0123456789AbCdEf._ofo._tcp.local.");
    let t4 = derive_discovery_tag(&key, "ofo-0123456789abcdef.local.");
    assert_eq!(t1, t2);
    assert_eq!(t1, t3);
    assert_eq!(t1, t4);
    assert_eq!(
        canonicalize_ephemeral_label("  OFO-AbCd._ofo._tcp.local. "),
        "ofo-abcd"
    );

    let hex_tag = HEXLOWER.encode(&t1);
    assert_eq!(parse_discovery_tag_hex(&hex_tag), Some(t1));
    assert_eq!(
        parse_discovery_tag_hex(&hex_tag.to_ascii_uppercase()),
        Some(t1)
    );
    assert_eq!(parse_discovery_tag_hex(""), None);
    assert_eq!(parse_discovery_tag_hex("abcd"), None);
    assert_eq!(parse_discovery_tag_hex("zzzzzzzzzzzzzzzz"), None);
    assert_eq!(parse_discovery_tag_hex("0123456789abcdef0"), None);

    let txt = build_txt_properties_with_tag(NodeMode::Target, false, Some(t1));
    assert!(txt.iter().any(|(k, v)| *k == "dt" && v == &hex_tag));
}

#[test]
fn mdns_advertiser_rotate_identity_respects_hidden_visibility() {
    let dir = secure_temp_dir();
    let node = OfoNode::open(dir.path(), NodeMode::Target).unwrap();
    let adv = MdnsAdvertiser::new_without_daemon(&node, 45_124, Visibility::Hidden).unwrap();
    assert!(!adv.is_advertising());

    let new_key = zeroize::Zeroizing::new([0x99u8; 32]);
    adv.rotate_identity(new_key).unwrap();
    assert!(!adv.is_advertising());
    assert_eq!(adv.visibility(), Visibility::Hidden);

    adv.set_visibility(Visibility::Discoverable).unwrap();
    let first_label = adv.advertised_instance().unwrap();
    adv.rotate_identity(zeroize::Zeroizing::new([0xAAu8; 32]))
        .unwrap();
    let second_label = adv.advertised_instance().unwrap();
    assert_ne!(first_label, second_label);
}

#[tokio::test]
async fn happy_eyeballs_prefers_tag_match_skips_bystander_and_self_heals_after_revocation() {
    let ctrl_a_dir = secure_temp_dir();
    let ctrl_b_dir = secure_temp_dir();
    let tgt_dir = secure_temp_dir();

    let ctrl_a = Arc::new(OfoNode::open(ctrl_a_dir.path(), NodeMode::Controller).unwrap());
    let ctrl_b = Arc::new(OfoNode::open(ctrl_b_dir.path(), NodeMode::Controller).unwrap());
    let tgt = Arc::new(OfoNode::open(tgt_dir.path(), NodeMode::Target).unwrap());

    let tgt_id = *tgt.identity().node_id();
    let tgt_pub = *tgt.identity().public_key();
    for ctrl in [&ctrl_a, &ctrl_b] {
        tgt.target_db()
            .unwrap()
            .upsert_paired_controller(&PairedControllerRecord {
                controller_node_id: *ctrl.identity().node_id(),
                display_id: ctrl.identity().display_id().to_owned(),
                name: String::new(),
                static_pubkey: *ctrl.identity().public_key(),
                paired_at_unix_ms: 1,
                revoked: false,
                version: String::new(),
                platform: String::new(),
            })
            .unwrap();
        ctrl.controller_db()
            .unwrap()
            .upsert_peer(&PeerRecord {
                node_id: tgt_id,
                display_id: tgt.identity().display_id().to_owned(),
                name: String::new(),
                static_pubkey: tgt_pub,
                paired_at_unix_ms: 1,
                revoked: false,
                version: String::new(),
                platform: String::new(),
            })
            .unwrap();
    }

    let (shut_tx, shut_rx) = watch::channel(false);
    let tgt_rt = Arc::new(OfoNodeRuntime::builder(Arc::clone(&tgt)).build());
    let listener = TargetTcpListener::bind(tgt_rt, IpAddr::V4(Ipv4Addr::LOCALHOST), Some(0))
        .await
        .unwrap();
    let tgt_addr = listener.local_addr();
    let tgt_task = tokio::spawn(listener.serve(shut_rx.clone()));

    // Bystander counts accepted TCP connections to prove tag-matching skips it completely.
    let bystander_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let bystander_listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .unwrap();
    let bystander_addr = bystander_listener.local_addr().unwrap();
    let hits_clone = Arc::clone(&bystander_hits);
    let mut shut_bystander = shut_rx.clone();
    let bystander_task = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = shut_bystander.changed() => break,
                res = bystander_listener.accept() => {
                    if let Ok((_stream, _)) = res {
                        hits_clone.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    }
                }
            }
        }
    });

    let initial_key = tgt.target_db().unwrap().discovery_key().unwrap();
    let initial_label = "ofo-target000000001";
    let initial_tag = derive_discovery_tag(&initial_key, initial_label);

    // Seed ctrl_b with a stale cached IP pointing to the bystander AND the current discovery_key.
    let cdb_b = ctrl_b.controller_db().unwrap();
    cdb_b
        .record_authenticated_endpoint(&tgt_id, &bystander_addr.to_string(), 1)
        .unwrap();
    cdb_b.set_peer_discovery_key(&tgt_id, &initial_key).unwrap();

    let warm = WarmDiscoveryCache::new();
    warm.upsert_candidate(DiscoveredEndpoint {
        addr: bystander_addr,
        ephemeral_label: "ofo-bystander000001".into(),
        pairing_open: false,
        discovery_tag: Some([0xDEu8; 8]),
    });
    warm.upsert_candidate(DiscoveredEndpoint {
        addr: tgt_addr,
        ephemeral_label: initial_label.into(),
        pairing_open: false,
        discovery_tag: Some(initial_tag),
    });
    let neg = NegativeEndpointCache::default();
    let cfg = HappyEyeballsConfig {
        cached_head_start_ms: 150,
        max_concurrent_probes: 4,
        probe_timeout_ms: 400,
        total_budget_ms: 1_500,
    };

    // 1. Tag match beats stale primary_cached (DHCP reuse) -> ZERO TCP hits on bystander.
    let (sess, _) = open_session_happy_eyeballs(
        &ctrl_b,
        &tgt_id,
        &warm,
        &neg,
        cfg,
        None,
        ControllerSessionConfig::default(),
        Arc::new(ManualClockSource::new(10)),
    )
    .await
    .unwrap();
    assert!(sess.peer_hello().target);
    assert_eq!(
        cdb_b.list_endpoints(&tgt_id).unwrap()[0].addr,
        tgt_addr.to_string()
    );
    assert_eq!(
        bystander_hits.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "bystander must not receive a TCP probe when a tag-matching candidate exists"
    );
    drop(sess);

    // 2. Revoking ctrl_a rotates Target's discovery_key. Simulate rotated mDNS label + dt.
    assert!(
        tgt.target_db()
            .unwrap()
            .revoke_controller_by_display_id(ctrl_a.identity().display_id())
            .unwrap()
    );
    let rotated_key = tgt.target_db().unwrap().discovery_key().unwrap();
    assert_ne!(*initial_key, *rotated_key);
    let rotated_label = "ofo-target000000002";
    let rotated_tag = derive_discovery_tag(&rotated_key, rotated_label);

    warm.clear();
    warm.upsert_candidate(DiscoveredEndpoint {
        addr: tgt_addr,
        ephemeral_label: rotated_label.into(),
        pairing_open: false,
        discovery_tag: Some(rotated_tag),
    });

    // Clear ctrl_b's cached endpoint so ctrl_b must rely on fallback probing with its stale key.
    let (sess2, _) = open_session_happy_eyeballs(
        &ctrl_b,
        &tgt_id,
        &warm,
        &neg,
        cfg,
        None,
        ControllerSessionConfig::default(),
        Arc::new(ManualClockSource::new(20)),
    )
    .await
    .unwrap();
    assert!(sess2.peer_hello().target);
    // Hello delivered the rotated discovery_key, so ctrl_b self-healed.
    assert_eq!(
        *cdb_b.get_peer_discovery_key(&tgt_id).unwrap().unwrap(),
        *rotated_key
    );
    drop(sess2);

    let _ = shut_tx.send(true);
    let _ = tgt_task.await;
    let _ = bystander_task.await;
}
