use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

use libofo_node::{
    ADMIN_SOCK_NAME, AdminServer, AuditDb, CONTROL_SOCK_NAME, ControlServer, DenyLocalAuth,
    IpcClient, NodeError, NodeMode, OfoNode, OfoNodeRuntime, admin_ops, boottime_now_ms,
    build_admin_frame,
};
use ofo_proto::{ProtoError, pb};
use rusqlite::Connection;
use tempfile::TempDir;
use tokio::sync::watch;

#[test]
fn audit_db_detects_middle_row_mutation_via_raw_sqlite() {
    let dir = TempDir::new().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let db_path = dir.path().join("audit.db");
    let audit = AuditDb::open(&db_path).unwrap();

    let actor = [0x42; 32];
    for i in 0..4u64 {
        let digest = *blake3::hash(format!("payload-{i}").as_bytes()).as_bytes();
        let (seq, _) = audit
            .append(actor, "device.status", 1, digest, 10_000 + i)
            .unwrap();
        assert_eq!(seq, i);
    }

    assert_eq!(audit.verify_integrity().unwrap().entry_count, 4);

    // Mutate middle row (seq = 1) directly via raw SQLite.
    let raw = Connection::open(&db_path).unwrap();
    raw.execute("UPDATE audit_log SET status_code = 99 WHERE seq = 1", [])
        .unwrap();
    drop(raw);

    let err = audit.verify_integrity().unwrap_err();
    assert!(
        matches!(
            err,
            NodeError::Proto(ProtoError::AuditChainMismatch { seq: 1 })
        ),
        "expected AuditChainMismatch at seq 1, got {err:?}"
    );
}

#[test]
fn audit_db_detects_middle_row_deletion_via_raw_sqlite() {
    let dir = TempDir::new().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let db_path = dir.path().join("audit.db");
    let audit = AuditDb::open(&db_path).unwrap();

    let actor = [0x55; 32];
    for i in 0..4u64 {
        let digest = *blake3::hash(format!("item-{i}").as_bytes()).as_bytes();
        audit
            .append(actor, "files.search", 1, digest, 20_000 + i)
            .unwrap();
    }

    assert!(audit.verify_integrity().is_ok());

    // Delete middle row (seq = 2) directly via raw SQLite.
    let raw = Connection::open(&db_path).unwrap();
    raw.execute("DELETE FROM audit_log WHERE seq = 2", [])
        .unwrap();
    drop(raw);

    let err = audit.verify_integrity().unwrap_err();
    assert!(
        matches!(
            err,
            NodeError::Proto(ProtoError::AuditChainMismatch { seq: 2 })
        ),
        "expected AuditChainMismatch at seq 2, got {err:?}"
    );
}

#[test]
fn role_gating_separates_databases_and_capabilities() {
    let ctrl_dir = TempDir::new().unwrap();
    fs::set_permissions(ctrl_dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let ctrl_node = OfoNode::open(ctrl_dir.path(), NodeMode::Controller).unwrap();
    assert!(ctrl_node.controller_db().is_some());
    assert!(ctrl_node.target_db().is_none());
    assert!(ctrl_node.audit_db().verify_integrity().is_ok());
    assert!(!ctrl_node.can_bind_target_listener());
    assert!(!ctrl_node.can_emit_discovery());
    assert!(ctrl_node.can_run_voice_or_intent());
    assert!(ctrl_dir.path().join("controller.db").exists());
    assert!(!ctrl_dir.path().join("target.db").exists());
    assert!(ctrl_dir.path().join("audit.db").exists());

    let tgt_dir = TempDir::new().unwrap();
    fs::set_permissions(tgt_dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let tgt_node = OfoNode::open(tgt_dir.path(), NodeMode::Target).unwrap();
    assert!(tgt_node.controller_db().is_none());
    assert!(tgt_node.target_db().is_some());
    assert!(tgt_node.audit_db().verify_integrity().is_ok());
    assert!(tgt_node.can_bind_target_listener());
    assert!(tgt_node.can_emit_discovery());
    assert!(!tgt_node.can_run_voice_or_intent());
    assert!(!tgt_dir.path().join("controller.db").exists());
    assert!(tgt_dir.path().join("target.db").exists());
    assert!(tgt_dir.path().join("audit.db").exists());
}

#[tokio::test]
async fn split_0600_ipc_servers_enforce_auth_and_kill_latch() {
    let dir = TempDir::new().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let node = Arc::new(OfoNode::open(dir.path(), NodeMode::Dual).unwrap());
    let runtime = Arc::new(
        OfoNodeRuntime::builder(Arc::clone(&node))
            .with_local_auth(Arc::new(libofo_node::SameUidLocalAuth))
            .build(),
    );

    let control_path = dir.path().join(CONTROL_SOCK_NAME);
    let admin_path = dir.path().join(ADMIN_SOCK_NAME);

    let control_srv = ControlServer::bind(&control_path, Arc::clone(&runtime) as _).unwrap();
    let admin_srv = AdminServer::bind(&admin_path, Arc::clone(&runtime) as _).unwrap();

    // Both sockets must be 0600.
    assert_eq!(
        fs::metadata(&control_path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(&admin_path).unwrap().permissions().mode() & 0o777,
        0o600
    );

    let (tx, rx) = watch::channel(false);
    let ctrl_task = tokio::spawn(control_srv.serve(rx.clone()));
    let admin_task = tokio::spawn(admin_srv.serve(rx));

    // 1. Ping & CapabilityList over control.sock
    let mut ctrl_client = IpcClient::connect(&control_path).await.unwrap();
    ctrl_client.ping().await.unwrap();
    let cap_resp = ctrl_client
        .request(pb::Frame {
            freshness_token: None,
            body: Some(pb::frame::Body::CapabilityListRequest(
                pb::CapabilityListRequest {},
            )),
        })
        .await
        .unwrap();
    assert!(matches!(
        cap_resp.body,
        Some(pb::frame::Body::CapabilityList(list)) if !list.capabilities.is_empty()
    ));

    // 2. Control socket rejects admin.* operations
    let rejected = ctrl_client
        .request(build_admin_frame(admin_ops::VISIBILITY_SET, vec![]))
        .await
        .unwrap();
    assert!(matches!(
        rejected.body,
        Some(pb::frame::Body::Error(e)) if e.code == pb::ErrorCode::Denied as i32
    ));

    // 3. Admin socket updates visibility & records audit entry
    let mut admin_client = IpcClient::connect(&admin_path).await.unwrap();
    admin_client.ping().await.unwrap();
    let vis_resp = admin_client
        .request(build_admin_frame(
            admin_ops::VISIBILITY_SET,
            vec![pb::Arg {
                name: "visibility".into(),
                value: Some(pb::arg::Value::StringValue("hidden".into())),
            }],
        ))
        .await
        .unwrap();
    assert!(matches!(
        vis_resp.body,
        Some(pb::frame::Body::Result(r)) if r.status == pb::Status::Ok as i32
    ));
    assert_eq!(
        node.target_db().unwrap().node_state().unwrap().visibility,
        libofo_node::Visibility::Hidden
    );

    // 4. Tier 9 control.kill on control.sock latches killed=true and blocks subsequent commands
    let kill_resp = ctrl_client
        .request(pb::Frame {
            freshness_token: None,
            body: Some(pb::frame::Body::Command(pb::Command {
                meta: Some(pb::RequestMeta {
                    id: vec![1; 16],
                    protocol_version: 1,
                    target_node: node.identity().node_id().to_vec(),
                    freshness_token: Vec::new(),
                    user_id: String::new(),
                    auth_method: pb::AuthMethod::DeviceUnlock as i32,
                    origin: pb::Origin::Text as i32,
                    issued_at_unix_ms: boottime_now_ms(),
                    dry_run: false,
                }),
                batch_id: None,
                capability: "control.kill".into(),
                args: Vec::new(),
            })),
        })
        .await
        .unwrap();
    assert!(matches!(
        kill_resp.body,
        Some(pb::frame::Body::Result(r)) if r.status == pb::Status::Killed as i32
    ));

    let blocked = ctrl_client
        .request(pb::Frame {
            freshness_token: None,
            body: Some(pb::frame::Body::Command(pb::Command {
                meta: None,
                batch_id: None,
                capability: "device.battery".into(),
                args: Vec::new(),
            })),
        })
        .await
        .unwrap();
    assert!(matches!(
        blocked.body,
        Some(pb::frame::Body::Error(e)) if e.code == pb::ErrorCode::Killed as i32
    ));

    // 5. Clear kill via admin.sock
    let unkill = admin_client
        .request(build_admin_frame(
            admin_ops::KILL_LOCAL,
            vec![pb::Arg {
                name: "killed".into(),
                value: Some(pb::arg::Value::BoolValue(false)),
            }],
        ))
        .await
        .unwrap();
    assert!(matches!(
        unkill.body,
        Some(pb::frame::Body::Result(r)) if r.status == pb::Status::Ok as i32
    ));
    assert!(!node.target_db().unwrap().node_state().unwrap().killed);
    assert!(node.audit_db().verify_integrity().is_ok());

    let _ = tx.send(true);
    ctrl_task.await.unwrap().unwrap();
    admin_task.await.unwrap().unwrap();
    assert!(!control_path.exists());
    assert!(!admin_path.exists());
}

#[tokio::test]
async fn admin_server_denies_mutation_when_fresh_local_auth_fails() {
    let dir = TempDir::new().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let node = Arc::new(OfoNode::open(dir.path(), NodeMode::Target).unwrap());
    let runtime = Arc::new(
        OfoNodeRuntime::builder(Arc::clone(&node))
            .with_local_auth(Arc::new(DenyLocalAuth))
            .build(),
    );

    let admin_path = dir.path().join(ADMIN_SOCK_NAME);
    let admin_srv = AdminServer::bind(&admin_path, runtime).unwrap();
    let (tx, rx) = watch::channel(false);
    let task = tokio::spawn(admin_srv.serve(rx));

    let mut client = IpcClient::connect(&admin_path).await.unwrap();
    let resp = client
        .request(build_admin_frame(
            admin_ops::VISIBILITY_SET,
            vec![pb::Arg {
                name: "visibility".into(),
                value: Some(pb::arg::Value::StringValue("discoverable".into())),
            }],
        ))
        .await
        .unwrap();
    assert!(matches!(
        resp.body,
        Some(pb::frame::Body::Error(e))
            if e.code == pb::ErrorCode::NeedsUnlock as i32
                || e.code == pb::ErrorCode::Denied as i32
    ));
    // Target state must remain unchanged (discoverable).
    assert_eq!(
        node.target_db().unwrap().node_state().unwrap().visibility,
        libofo_node::Visibility::Discoverable
    );

    let _ = tx.send(true);
    task.await.unwrap().unwrap();
}
