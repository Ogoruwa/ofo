//! Regression tests for revocation, admin auth defaults, listener caps and Kill fallback.

use std::fs;
use std::net::{IpAddr, Ipv4Addr};
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::Duration;

use libofo_node::transport::listener::MAX_PENDING_HANDSHAKES_PER_IP;
use libofo_node::{
    ADMIN_SOCK_NAME, AdminServer, ControllerSession, GrantPolicy, IpcClient, NodeMode, OfoNode,
    OfoNodeRuntime, PairedControllerRecord, PeerRecord, TargetTcpListener, admin_ops,
    build_admin_frame, dispatch_kill_resilient,
};
use ofo_proto::{PROTOCOL_VERSION, pb};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::watch;
use tokio::time::timeout;

const LOCAL: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

fn node(mode: NodeMode) -> (TempDir, Arc<OfoNode>) {
    let dir = TempDir::new().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let node = Arc::new(OfoNode::open(dir.path(), mode).unwrap());
    (dir, node)
}

fn record(ctrl: &OfoNode, revoked: bool) -> PairedControllerRecord {
    PairedControllerRecord {
        controller_node_id: *ctrl.identity().node_id(),
        display_id: ctrl.identity().display_id().to_owned(),
        name: "phone".into(),
        static_pubkey: *ctrl.identity().public_key(),
        paired_at_unix_ms: 1,
        revoked,
        version: String::new(),
        platform: String::new(),
    }
}

fn grant(tgt: &OfoNode, ctrl: &OfoNode, cap: &str) {
    tgt.target_db()
        .unwrap()
        .set_controller_grant(ctrl.identity().node_id(), cap, GrantPolicy::Run, 1)
        .unwrap();
}

fn grant_of(tgt: &OfoNode, ctrl: &OfoNode, cap: &str) -> Option<GrantPolicy> {
    tgt.target_db()
        .unwrap()
        .get_controller_grant(ctrl.identity().node_id(), cap)
        .unwrap()
}

#[test]
fn revocation_deletes_grants_and_repairing_starts_empty() {
    let (_a, ctrl) = node(NodeMode::Controller);
    let (_b, tgt) = node(NodeMode::Target);
    let db = tgt.target_db().unwrap();
    db.upsert_paired_controller(&record(&ctrl, false)).unwrap();
    grant(&tgt, &ctrl, "device.battery");

    db.revoke_controller_by_display_id(ctrl.identity().display_id())
        .unwrap();
    assert!(grant_of(&tgt, &ctrl, "device.battery").is_none());

    db.upsert_paired_controller(&record(&ctrl, false)).unwrap();
    assert!(grant_of(&tgt, &ctrl, "device.battery").is_none());
}

#[test]
fn repairing_a_legacy_revoked_row_drops_stale_grants() {
    let (_a, ctrl) = node(NodeMode::Controller);
    let (_b, tgt) = node(NodeMode::Target);
    let db = tgt.target_db().unwrap();
    db.upsert_paired_controller(&record(&ctrl, true)).unwrap();
    grant(&tgt, &ctrl, "device.battery");

    db.upsert_paired_controller(&record(&ctrl, false)).unwrap();
    assert!(grant_of(&tgt, &ctrl, "device.battery").is_none());
}

#[tokio::test]
async fn unauthenticated_connections_are_capped_per_ip() {
    let (_d, tgt) = node(NodeMode::Target);
    let rt = Arc::new(OfoNodeRuntime::new(tgt));
    let listener = TargetTcpListener::bind(rt, LOCAL, Some(0)).await.unwrap();
    let addr = listener.local_addr();
    let (tx, rx) = watch::channel(false);
    let task = tokio::spawn(listener.serve(rx));

    let mut held = Vec::new();
    for _ in 0..MAX_PENDING_HANDSHAKES_PER_IP {
        held.push(TcpStream::connect(addr).await.unwrap());
    }
    let mut extra = TcpStream::connect(addr).await.unwrap();
    let mut buf = [0u8; 1];
    // Dropped well before the 5 s handshake timeout.
    let read = timeout(Duration::from_secs(2), extra.read(&mut buf))
        .await
        .expect("excess connection was not dropped");
    assert!(matches!(read, Ok(0) | Err(_)));

    let _ = tx.send(true);
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn default_admin_auth_allows_tightening_only() {
    let (dir, tgt) = node(NodeMode::Target);
    let path = dir.path().join(ADMIN_SOCK_NAME);
    let srv = AdminServer::bind(&path, Arc::new(OfoNodeRuntime::new(Arc::clone(&tgt)))).unwrap();
    let (tx, rx) = watch::channel(false);
    let task = tokio::spawn(srv.serve(rx));
    let mut client = IpcClient::connect(&path).await.unwrap();

    let kill = |killed| {
        build_admin_frame(
            admin_ops::KILL_LOCAL,
            vec![pb::Arg {
                name: "killed".into(),
                value: Some(pb::arg::Value::BoolValue(killed)),
            }],
        )
    };
    let on = client.request(kill(true)).await.unwrap();
    assert!(matches!(on.body, Some(pb::frame::Body::Result(_))));
    let off = client.request(kill(false)).await.unwrap();
    assert!(matches!(
        off.body,
        Some(pb::frame::Body::Error(e))
            if e.code == pb::ErrorCode::NeedsUnlock as i32
                || e.code == pb::ErrorCode::Denied as i32
    ));
    assert!(tgt.target_db().unwrap().node_state().unwrap().killed);

    let _ = tx.send(true);
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn kill_falls_back_when_the_primary_socket_is_dead() {
    let (_a, ctrl) = node(NodeMode::Controller);
    let (_b, tgt) = node(NodeMode::Target);
    tgt.target_db()
        .unwrap()
        .upsert_paired_controller(&record(&ctrl, false))
        .unwrap();
    ctrl.controller_db()
        .unwrap()
        .upsert_peer(&PeerRecord {
            node_id: *tgt.identity().node_id(),
            display_id: tgt.identity().display_id().to_owned(),
            name: "desk".into(),
            static_pubkey: *tgt.identity().public_key(),
            paired_at_unix_ms: 1,
            revoked: false,
            version: String::new(),
            platform: String::new(),
        })
        .unwrap();
    grant(&tgt, &ctrl, "control.kill");

    let rt = Arc::new(OfoNodeRuntime::new(Arc::clone(&tgt)));
    let listener = TargetTcpListener::bind(rt, LOCAL, Some(0)).await.unwrap();
    let addr = listener.local_addr();
    let (tx, rx) = watch::channel(false);
    let task = tokio::spawn(listener.serve(rx));

    let tgt_id = *tgt.identity().node_id();
    let (mut sess, _) = ControllerSession::open(&ctrl, &tgt_id, addr, None)
        .await
        .unwrap();
    // Break the primary socket so the first send fails.
    sess.ik_session_mut()
        .framed_mut()
        .get_mut()
        .shutdown()
        .await
        .unwrap();

    let cmd = pb::Command {
        meta: Some(pb::RequestMeta {
            id: vec![9; 16],
            protocol_version: u32::from(PROTOCOL_VERSION),
            target_node: tgt_id.to_vec(),
            freshness_token: Vec::new(),
            user_id: String::new(),
            auth_method: pb::AuthMethod::DeviceUnlock as i32,
            origin: pb::Origin::Text as i32,
            issued_at_unix_ms: 1,
            dry_run: false,
        }),
        batch_id: None,
        capability: "control.kill".into(),
        args: Vec::new(),
    };
    let reply =
        dispatch_kill_resilient(&mut sess, &ctrl, &tgt_id, addr, cmd, Duration::from_secs(1))
            .await
            .unwrap();
    assert!(matches!(
        reply.body,
        Some(pb::frame::Body::Result(r)) if r.status == pb::Status::Killed as i32
    ));

    let _ = tx.send(true);
    task.await.unwrap().unwrap();
}

#[test]
fn keyed_audit_rejects_a_checkpoint_it_did_not_sign() {
    let dir = TempDir::new().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let path = dir.path().join("audit.db");
    let db = libofo_node::AuditDb::open_keyed(&path, [1; 32]).unwrap();
    db.append([2; 32], "device.battery", 1, [3; 32], 1).unwrap();
    assert!(db.verify_integrity().is_ok());

    let other = libofo_node::AuditDb::open_keyed(&path, [9; 32]).unwrap();
    assert!(other.verify_integrity().is_err());
    assert!(
        other
            .append([2; 32], "device.battery", 1, [3; 32], 2)
            .is_err()
    );

    // An unkeyed rewrite leaves the MAC stale.
    let unkeyed = libofo_node::AuditDb::open(&path).unwrap();
    unkeyed.append([2; 32], "forged", 1, [3; 32], 3).unwrap();
    assert!(db.verify_integrity().is_err());
}

#[tokio::test]
async fn kill_cannot_be_cleared_when_auditing_fails() {
    let (dir, tgt) = node(NodeMode::Target);
    let rt = Arc::new(
        OfoNodeRuntime::builder(Arc::clone(&tgt))
            .with_local_auth(Arc::new(libofo_node::SameUidLocalAuth))
            .build(),
    );
    let path = dir.path().join(ADMIN_SOCK_NAME);
    let srv = AdminServer::bind(&path, rt).unwrap();
    let (tx, rx) = watch::channel(false);
    let task = tokio::spawn(srv.serve(rx));
    let mut client = IpcClient::connect(&path).await.unwrap();

    rusqlite::Connection::open(dir.path().join("audit.db"))
        .unwrap()
        .execute_batch("DROP TABLE audit_log")
        .unwrap();

    let kill = |killed| {
        build_admin_frame(
            admin_ops::KILL_LOCAL,
            vec![pb::Arg {
                name: "killed".into(),
                value: Some(pb::arg::Value::BoolValue(killed)),
            }],
        )
    };
    // Latching still works; clearing is refused.
    let on = client.request(kill(true)).await.unwrap();
    assert!(matches!(on.body, Some(pb::frame::Body::Result(_))));
    let off = client.request(kill(false)).await.unwrap();
    assert!(matches!(off.body, Some(pb::frame::Body::Error(_))));
    assert!(tgt.target_db().unwrap().node_state().unwrap().killed);

    let _ = tx.send(true);
    task.await.unwrap().unwrap();
}

#[test]
fn settings_are_range_checked_all_or_nothing_and_persisted() {
    let (dir, n) = node(NodeMode::Target);
    assert_eq!(n.settings().max_sessions_per_controller, 4);
    assert!(
        n.update_settings(&[("max_sessions_per_controller", 1)])
            .is_err()
    );
    assert!(n.update_settings(&[("freshness_token_ttl_ms", 1)]).is_err());
    assert!(
        n.update_settings(&[
            ("max_sessions_per_controller", 6),
            ("kill_ack_timeout_ms", 9_999),
        ])
        .is_err()
    );
    assert_eq!(n.settings().max_sessions_per_controller, 4);

    n.update_settings(&[("max_sessions_per_controller", 2)])
        .unwrap();
    drop(n);
    let reopened = OfoNode::open(dir.path(), NodeMode::Target).unwrap();
    assert_eq!(reopened.settings().max_sessions_per_controller, 2);
}

#[tokio::test]
async fn a_new_session_evicts_the_controllers_oldest_one() {
    let (_a, ctrl) = node(NodeMode::Controller);
    let (_b, tgt) = node(NodeMode::Target);
    tgt.target_db()
        .unwrap()
        .upsert_paired_controller(&record(&ctrl, false))
        .unwrap();
    ctrl.controller_db()
        .unwrap()
        .upsert_peer(&PeerRecord {
            node_id: *tgt.identity().node_id(),
            display_id: tgt.identity().display_id().to_owned(),
            name: "desk".into(),
            static_pubkey: *tgt.identity().public_key(),
            paired_at_unix_ms: 1,
            revoked: false,
            version: String::new(),
            platform: String::new(),
        })
        .unwrap();
    tgt.update_settings(&[("max_sessions_per_controller", 2)])
        .unwrap();

    let rt = Arc::new(OfoNodeRuntime::new(Arc::clone(&tgt)));
    let listener = TargetTcpListener::bind(rt, LOCAL, Some(0)).await.unwrap();
    let addr = listener.local_addr();
    let (tx, rx) = watch::channel(false);
    let task = tokio::spawn(listener.serve(rx));

    let id = *tgt.identity().node_id();
    let (mut first, _) = ControllerSession::open(&ctrl, &id, addr, None)
        .await
        .unwrap();
    let (_second, _) = ControllerSession::open(&ctrl, &id, addr, None)
        .await
        .unwrap();
    let (mut third, _) = ControllerSession::open(&ctrl, &id, addr, None)
        .await
        .unwrap();

    third.send_keepalive().await.unwrap();
    assert!(first.send_keepalive().await.is_err());

    let _ = tx.send(true);
    task.await.unwrap().unwrap();
}
