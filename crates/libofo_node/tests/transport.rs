use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

use bytes::Bytes;
use futures_util::SinkExt;
use libofo_node::{
    FALLBACK_PORT_MAX, FALLBACK_PORT_MIN, GrantPolicy, IpHandshakeRateLimiter, NodeMode, OfoNode,
    OfoNodeRuntime, PairedControllerRecord, PeerRecord, PersistedTransportConfig,
    TRANSPORT_CONFIG_NAME, TargetTcpListener, TransportError, boottime_now_ms, connect_ik,
};
use ofo_proto::{HandshakePattern, PROTOCOL_VERSION, Preamble, pb, wire_length_codec};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio_util::codec::Framed;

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

#[tokio::test]
async fn role_gating_forbids_controller_listener_and_target_initiator() {
    let ctrl_dir = secure_temp_dir();
    let ctrl_node = Arc::new(OfoNode::open(ctrl_dir.path(), NodeMode::Controller).unwrap());
    let ctrl_rt = Arc::new(OfoNodeRuntime::new(Arc::clone(&ctrl_node)));

    let bind_err =
        match TargetTcpListener::bind(ctrl_rt, IpAddr::V4(Ipv4Addr::LOCALHOST), Some(0)).await {
            Ok(_) => panic!("controller-only node must never bind a TCP listener"),
            Err(e) => e,
        };
    assert!(matches!(bind_err, TransportError::RoleDenied(_)));

    let tgt_dir = secure_temp_dir();
    let tgt_node = OfoNode::open(tgt_dir.path(), NodeMode::Target).unwrap();
    let dummy_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 15_615);
    let conn_err = connect_ik(&tgt_node, &[0xAA; 32], dummy_addr)
        .await
        .unwrap_err();
    assert!(matches!(conn_err, TransportError::RoleDenied(_)));
}

#[tokio::test]
async fn port_collision_falls_back_to_40000_60000_and_persists_0600_config() {
    // Occupy a local port to simulate another OS user's Node holding the primary port.
    let blocker = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let occupied_port = blocker.local_addr().unwrap().port();

    let dir = secure_temp_dir();
    let node = Arc::new(OfoNode::open(dir.path(), NodeMode::Target).unwrap());
    let rt = Arc::new(OfoNodeRuntime::new(Arc::clone(&node)));

    let listener = TargetTcpListener::bind(
        Arc::clone(&rt) as _,
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        Some(occupied_port),
    )
    .await
    .unwrap();

    let info = *listener.bound_info();
    assert!(info.used_fallback);
    assert_eq!(info.requested_port, occupied_port);
    assert!(
        (FALLBACK_PORT_MIN..=FALLBACK_PORT_MAX).contains(&info.local_addr.port()),
        "fallback port {} outside 40000..=60000",
        info.local_addr.port()
    );

    let cfg_path = dir.path().join(TRANSPORT_CONFIG_NAME);
    assert!(cfg_path.exists());
    assert_eq!(
        fs::metadata(&cfg_path).unwrap().permissions().mode() & 0o777,
        0o600
    );

    let persisted = PersistedTransportConfig::load(dir.path())
        .unwrap()
        .expect("transport.json should be persisted");
    assert_eq!(persisted.port, info.local_addr.port());
    assert_eq!(persisted.fallback_from, Some(occupied_port));

    // Drop the listener and confirm subsequent startup with `preferred_port = None` reuses persisted port.
    let saved_port = persisted.port;
    drop(listener);

    let restarted = TargetTcpListener::bind(rt, IpAddr::V4(Ipv4Addr::LOCALHOST), None)
        .await
        .unwrap();
    assert!(!restarted.bound_info().used_fallback);
    assert_eq!(restarted.local_addr().port(), saved_port);
    drop(blocker);
}

#[tokio::test]
async fn noise_ik_authenticates_derives_source_node_enforces_default_deny_and_audits() {
    let ctrl_dir = secure_temp_dir();
    let tgt_dir = secure_temp_dir();

    let ctrl_node = OfoNode::open(ctrl_dir.path(), NodeMode::Controller).unwrap();
    let tgt_node = Arc::new(OfoNode::open(tgt_dir.path(), NodeMode::Target).unwrap());
    pair_nodes(&ctrl_node, &tgt_node);

    let tgt_rt = Arc::new(OfoNodeRuntime::new(Arc::clone(&tgt_node)));
    let listener = TargetTcpListener::bind(tgt_rt, IpAddr::V4(Ipv4Addr::LOCALHOST), Some(0))
        .await
        .unwrap();
    let addr = listener.local_addr();

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let srv_task = tokio::spawn(listener.serve(shutdown_rx));

    let mut session = connect_ik(&ctrl_node, tgt_node.identity().node_id(), addr)
        .await
        .unwrap();
    assert_eq!(session.peer_node_id(), tgt_node.identity().node_id());

    // 1. Default deny-all after pairing: dry_run command must be refused before grant.
    let build_cmd = |id_byte: u8, target_node: Vec<u8>| pb::Frame {
        freshness_token: None,
        body: Some(pb::frame::Body::Command(pb::Command {
            meta: Some(pb::RequestMeta {
                id: vec![id_byte; 16],
                protocol_version: u32::from(PROTOCOL_VERSION),
                target_node,
                freshness_token: Vec::new(),
                user_id: "spoofed-owner".into(),
                auth_method: pb::AuthMethod::DeviceUnlock as i32,
                origin: pb::Origin::Text as i32,
                issued_at_unix_ms: 1_798_156_800_000,
                dry_run: true,
            }),
            batch_id: None,
            capability: "device.battery".into(),
            args: Vec::new(),
        })),
    };

    session
        .send_frame(&build_cmd(1, tgt_node.identity().node_id().to_vec()))
        .await
        .unwrap();
    let denied = session.next_frame().await.unwrap().unwrap();
    assert!(matches!(
        denied.body,
        Some(pb::frame::Body::Error(e)) if e.code == pb::ErrorCode::Denied as i32
    ));

    // 2. Grant `device.battery` to this Controller on the Target.
    tgt_node
        .target_db()
        .unwrap()
        .set_controller_grant(
            ctrl_node.identity().node_id(),
            "device.battery",
            GrantPolicy::Run,
            1_798_156_800_100,
        )
        .unwrap();

    // 3. Mismatched `target_node` must still be rejected.
    session
        .send_frame(&build_cmd(2, vec![0xFF; 32]))
        .await
        .unwrap();
    let wrong_target = session.next_frame().await.unwrap().unwrap();
    assert!(matches!(
        wrong_target.body,
        Some(pb::frame::Body::Error(e)) if e.code == pb::ErrorCode::Denied as i32
    ));

    // 4. Valid command succeeds and `audit.db` attributes `actor_node_id` to the Noise-derived Controller `node_id`.
    session
        .send_frame(&build_cmd(3, tgt_node.identity().node_id().to_vec()))
        .await
        .unwrap();
    let ok = session.next_frame().await.unwrap().unwrap();
    assert!(matches!(
        ok.body,
        Some(pb::frame::Body::Result(r)) if r.status == pb::Status::Ok as i32
    ));

    let audit_entries = tgt_node.audit_db().list_entries(10, None).unwrap();
    assert_eq!(audit_entries.len(), 1);
    assert_eq!(
        &audit_entries[0].actor_node_id,
        ctrl_node.identity().node_id()
    );
    assert_eq!(audit_entries[0].capability, "device.battery");

    // 5. Revoking the Controller immediately terminates the live session on the next frame.
    tgt_node
        .target_db()
        .unwrap()
        .revoke_controller_by_display_id(ctrl_node.identity().display_id())
        .unwrap();
    // No frame is sent: revocation alone must close the session.
    let after_revoke =
        tokio::time::timeout(std::time::Duration::from_secs(3), session.next_frame())
            .await
            .expect("revoked session was not closed")
            .unwrap();
    assert!(
        after_revoke.is_none(),
        "expected immediate EOF after revocation, got {after_revoke:?}"
    );

    let _ = shutdown_tx.send(true);
    srv_task.await.unwrap().unwrap();
}

async fn send_raw_ik_msg1_and_read_reply(
    addr: SocketAddr,
    initiator_priv: &[u8; 32],
    responder_pub: &[u8; 32],
    msg1_payload: &[u8],
) -> Vec<u8> {
    let preamble = Preamble::new(HandshakePattern::Ik).to_bytes();
    let mut hs = snow::Builder::new(HandshakePattern::Ik.noise_params())
        .prologue(&preamble)
        .unwrap()
        .local_private_key(initiator_priv)
        .unwrap()
        .remote_public_key(responder_pub)
        .unwrap()
        .build_initiator()
        .unwrap();

    let mut msg1 = [0u8; 256];
    let len = hs.write_message(msg1_payload, &mut msg1).unwrap();

    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(&preamble).await.unwrap();
    let mut framed = Framed::new(stream, wire_length_codec());
    framed
        .send(Bytes::copy_from_slice(&msg1[..len]))
        .await
        .unwrap();

    let mut raw_stream = framed.into_inner();
    let mut out = Vec::new();
    let _ = raw_stream.read_to_end(&mut out).await;
    out
}

#[tokio::test]
async fn target_silently_drops_replayed_counter_0rtt_payload_unknown_peer_and_rate_limits() {
    let ctrl_dir = secure_temp_dir();
    let stranger_dir = secure_temp_dir();
    let tgt_dir = secure_temp_dir();

    let ctrl_node = OfoNode::open(ctrl_dir.path(), NodeMode::Controller).unwrap();
    let stranger_node = OfoNode::open(stranger_dir.path(), NodeMode::Controller).unwrap();
    let tgt_node = Arc::new(OfoNode::open(tgt_dir.path(), NodeMode::Target).unwrap());
    pair_nodes(&ctrl_node, &tgt_node);

    let tgt_rt = Arc::new(OfoNodeRuntime::new(Arc::clone(&tgt_node)));
    let limiter = Arc::new(IpHandshakeRateLimiter::new(60_000, 4));
    let listener = TargetTcpListener::bind(tgt_rt, IpAddr::V4(Ipv4Addr::LOCALHOST), Some(0))
        .await
        .unwrap()
        .with_rate_limiter(Arc::clone(&limiter));
    let addr = listener.local_addr();

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let srv_task = tokio::spawn(listener.serve(shutdown_rx));

    // 1. Valid connection advances `last_seen` on Target.
    let mut ok_sess = connect_ik(&ctrl_node, tgt_node.identity().node_id(), addr)
        .await
        .unwrap();
    ok_sess
        .send_frame(&pb::Frame {
            freshness_token: None,
            body: Some(pb::frame::Body::Ping(pb::Ping {})),
        })
        .await
        .unwrap();
    assert!(matches!(
        ok_sess.next_frame().await.unwrap(),
        Some(pb::Frame {
            body: Some(pb::frame::Body::Pong(_)),
            ..
        })
    ));
    drop(ok_sess);

    // 2. Replayed/older counter (`counter = 1 <= last_seen`) -> silent drop (0 bytes written).
    let replay_bytes = send_raw_ik_msg1_and_read_reply(
        addr,
        ctrl_node.identity().private_key(),
        tgt_node.identity().public_key(),
        &1u64.to_be_bytes(),
    )
    .await;
    assert!(
        replay_bytes.is_empty(),
        "Target must write 0 bytes on replayed Msg 1, got {} bytes",
        replay_bytes.len()
    );

    // 3. 0-RTT payload smuggling (12 bytes instead of strictly 8-byte counter) -> silent drop (0 bytes written).
    let mut smuggled = Vec::from(u64::MAX.to_be_bytes());
    smuggled.extend_from_slice(b"0rtt");
    let zero_rtt_bytes = send_raw_ik_msg1_and_read_reply(
        addr,
        ctrl_node.identity().private_key(),
        tgt_node.identity().public_key(),
        &smuggled,
    )
    .await;
    assert!(
        zero_rtt_bytes.is_empty(),
        "Target must write 0 bytes on >8-byte Msg 1 payload"
    );

    // 4. Unpaired stranger Controller -> silent drop (0 bytes written).
    let stranger_bytes = send_raw_ik_msg1_and_read_reply(
        addr,
        stranger_node.identity().private_key(),
        tgt_node.identity().public_key(),
        &9_999_999_999_999u64.to_be_bytes(),
    )
    .await;
    assert!(
        stranger_bytes.is_empty(),
        "Target must write 0 bytes to unpaired Controller"
    );

    // 5. Invalid preamble (4th failure reaches `max_failures = 4`) -> rate limiter engages for 127.0.0.1.
    {
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(b"BAD\x01\x01").await.unwrap();
        let mut reply = Vec::new();
        let _ = s.read_to_end(&mut reply).await;
        assert!(reply.is_empty());
    }

    // Give the spawned handler task a brief moment to record the 4th failure.
    tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    assert!(limiter.is_blocked(IpAddr::V4(Ipv4Addr::LOCALHOST), boottime_now_ms()));

    // While rate-limited, even a fresh connection from 127.0.0.1 is silently dropped.
    let rate_dropped = connect_ik(&ctrl_node, tgt_node.identity().node_id(), addr)
        .await
        .unwrap_err();
    assert!(matches!(
        rate_dropped,
        TransportError::HandshakeDroppedOrTimeout { .. }
    ));

    let _ = shutdown_tx.send(true);
    srv_task.await.unwrap().unwrap();
}

#[tokio::test]
async fn failed_connections_preserve_cached_endpoints_and_classify_errors() {
    let ctrl_dir = secure_temp_dir();
    let real_tgt_dir = secure_temp_dir();
    let imposter_tgt_dir = secure_temp_dir();

    let ctrl_node = OfoNode::open(ctrl_dir.path(), NodeMode::Controller).unwrap();
    let real_tgt = Arc::new(OfoNode::open(real_tgt_dir.path(), NodeMode::Target).unwrap());
    let imposter_tgt = Arc::new(OfoNode::open(imposter_tgt_dir.path(), NodeMode::Target).unwrap());
    pair_nodes(&ctrl_node, &real_tgt);

    let real_id = *real_tgt.identity().node_id();
    let cdb = ctrl_node.controller_db().unwrap();

    // Seed a previously authenticated endpoint in `controller.db`.
    let cached_good = "192.168.50.10:15615";
    cdb.record_authenticated_endpoint(&real_id, cached_good, 1_000)
        .unwrap();

    // 1. ECONNREFUSED on a closed local port -> `ConnectionRefused` + cached endpoint untouched.
    let temp_sock = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let closed_addr = temp_sock.local_addr().unwrap();
    drop(temp_sock);

    let refused = connect_ik(&ctrl_node, &real_id, closed_addr)
        .await
        .unwrap_err();
    assert!(
        matches!(refused, TransportError::ConnectionRefused { addr } if addr == closed_addr),
        "expected ConnectionRefused, got {refused:?}"
    );
    let eps = cdb.list_endpoints(&real_id).unwrap();
    assert_eq!(eps.len(), 1);
    assert_eq!(eps[0].addr, cached_good);

    // 2. Wrong Target static key at `imposter_addr` -> silent drop -> `HandshakeDroppedOrTimeout`
    //    mentioning re-pairing, and cached endpoint STILL untouched!
    let imposter_rt = Arc::new(OfoNodeRuntime::new(Arc::clone(&imposter_tgt)));
    let imposter_listener =
        TargetTcpListener::bind(imposter_rt, IpAddr::V4(Ipv4Addr::LOCALHOST), Some(0))
            .await
            .unwrap();
    let imposter_addr = imposter_listener.local_addr();
    let (imp_tx, imp_rx) = watch::channel(false);
    let imp_task = tokio::spawn(imposter_listener.serve(imp_rx));

    let dropped = connect_ik(&ctrl_node, &real_id, imposter_addr)
        .await
        .unwrap_err();
    assert!(matches!(
        dropped,
        TransportError::HandshakeDroppedOrTimeout { addr } if addr == imposter_addr
    ));
    assert!(
        dropped.to_string().contains("re-pair"),
        "expected Measured Authority counter-desync hint in `{dropped}`"
    );
    let eps_after_fail = cdb.list_endpoints(&real_id).unwrap();
    assert_eq!(eps_after_fail.len(), 1);
    assert_eq!(eps_after_fail[0].addr, cached_good);

    // 3. Real Target comes online -> `connect_ik` succeeds and records the authenticated endpoint!
    let real_rt = Arc::new(OfoNodeRuntime::new(Arc::clone(&real_tgt)));
    let real_listener = TargetTcpListener::bind(real_rt, IpAddr::V4(Ipv4Addr::LOCALHOST), Some(0))
        .await
        .unwrap();
    let real_addr = real_listener.local_addr();
    let (real_tx, real_rx) = watch::channel(false);
    let real_task = tokio::spawn(real_listener.serve(real_rx));

    let _sess = connect_ik(&ctrl_node, &real_id, real_addr).await.unwrap();
    let eps_after_auth = cdb.list_endpoints(&real_id).unwrap();
    assert_eq!(eps_after_auth.len(), 2);
    assert_eq!(eps_after_auth[0].addr, real_addr.to_string());
    assert_eq!(eps_after_auth[1].addr, cached_good);

    let _ = imp_tx.send(true);
    let _ = real_tx.send(true);
    imp_task.await.unwrap().unwrap();
    real_task.await.unwrap().unwrap();
}
