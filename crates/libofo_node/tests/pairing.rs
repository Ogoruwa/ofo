use std::fs;
use std::net::{IpAddr, Ipv4Addr};
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use libofo_node::{
    ControllerSession, FnSasApproval, ManualClockSource, NodeMode, OfoNode, OfoNodeRuntime,
    PairingCoordinator, QrPairingPayload, TargetTcpListener, pair_with_qr, pair_with_short_code,
    upgrade_to_noise_framed,
};
use ofo_proto::{HandshakePattern, Preamble, derive_sas_commit, pb, wire_length_codec};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{Notify, watch};
use tokio_util::codec::Framed;
use zeroize::Zeroizing;

fn secure_temp_dir() -> TempDir {
    let dir = TempDir::new().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    dir
}

#[tokio::test]
async fn short_code_pairing_matches_sas_enforces_default_deny_and_enables_noise_ik() {
    let ctrl_dir = secure_temp_dir();
    let tgt_dir = secure_temp_dir();
    let ctrl_node = OfoNode::open(ctrl_dir.path(), NodeMode::Controller).unwrap();
    let tgt_node = Arc::new(OfoNode::open(tgt_dir.path(), NodeMode::Target).unwrap());

    let target_seen_sas: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let target_seen_clone = Arc::clone(&target_seen_sas);

    let coord = Arc::new(
        PairingCoordinator::new(Arc::clone(&tgt_node)).with_sas_hook(Arc::new(FnSasApproval(
            move |_peer_id: &str, code: &str| {
                *target_seen_clone.lock().unwrap() = Some(code.to_owned());
                true
            },
        ))),
    );

    let rt = Arc::new(
        OfoNodeRuntime::builder(Arc::clone(&tgt_node))
            .with_pairing_handler(Arc::clone(&coord) as _)
            .build(),
    );
    let listener = TargetTcpListener::bind(rt, IpAddr::V4(Ipv4Addr::LOCALHOST), Some(0))
        .await
        .unwrap()
        .with_pairing_coordinator(Arc::clone(&coord));
    let addr = listener.local_addr();
    let (tx, rx) = watch::channel(false);
    let srv_task = tokio::spawn(listener.serve(rx));

    // Arm 90 s short_code window.
    let (info, qr) = coord.arm_window(HandshakePattern::Xx, 90).unwrap();
    assert!(qr.is_none());
    assert!(coord.is_pairing_open());
    assert_eq!(info.listen_addrs, vec![addr.to_string()]);

    let ctrl_seen_sas: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let ctrl_seen_clone = Arc::clone(&ctrl_seen_sas);

    let outcome = pair_with_short_code(
        &ctrl_node,
        addr,
        "office-workstation",
        move |_peer_disp, code| async move {
            *ctrl_seen_clone.lock().unwrap() = Some(code);
            true
        },
    )
    .await
    .unwrap();

    assert_eq!(&outcome.peer_node_id, tgt_node.identity().node_id());
    // Single-shot: Pairing Mode must be closed immediately after pairing completes.
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(!coord.is_pairing_open());

    // Both sides must have computed the exact same 6-digit zero-padded SAS code.
    let c_code = ctrl_seen_sas.lock().unwrap().clone().unwrap();
    let t_code = target_seen_sas.lock().unwrap().clone().unwrap();
    assert_eq!(c_code.len(), 6);
    assert!(c_code.chars().all(|c| c.is_ascii_digit()));
    assert_eq!(c_code, t_code);

    // Default deny-all: Target stored the paired Controller with ZERO capability grants.
    let tdb = tgt_node.target_db().unwrap();
    let paired = tdb
        .get_paired_controller(ctrl_node.identity().node_id())
        .unwrap()
        .expect("Controller must be persisted in target.db");
    assert!(!paired.revoked);
    assert!(
        tdb.list_controller_grants(Some(ctrl_node.identity().node_id()))
            .unwrap()
            .is_empty(),
        "pairing must grant zero permissions by default"
    );

    // Paired keys must immediately authenticate a 1-RTT Noise_IK ControllerSession!
    let (mut ik_sess, manifest) =
        ControllerSession::open(&ctrl_node, tgt_node.identity().node_id(), addr, None)
            .await
            .unwrap();
    assert!(manifest.is_some());
    ik_sess.send_keepalive().await.unwrap();
    drop(ik_sess);

    // Simulate a severe forward-skewed `Noise_IK` counter desync on the Target (e.g. Controller DB restored)
    // and verify that re-pairing cures the desync!
    tdb.check_and_advance_ik_seen(ctrl_node.identity().node_id(), i64::MAX as u64 - 1)
        .unwrap();
    assert!(
        ControllerSession::open(&ctrl_node, tgt_node.identity().node_id(), addr, None)
            .await
            .is_err(),
        "desynced counter must be dropped before re-pairing"
    );

    coord.arm_window(HandshakePattern::Xx, 90).unwrap();
    pair_with_short_code(&ctrl_node, addr, "office-workstation", |_, _| async move {
        true
    })
    .await
    .unwrap();

    let (mut recovered_sess, _) =
        ControllerSession::open(&ctrl_node, tgt_node.identity().node_id(), addr, None)
            .await
            .unwrap();
    recovered_sess.send_keepalive().await.unwrap();

    let _ = tx.send(true);
    srv_task.await.unwrap().unwrap();
}

#[tokio::test]
async fn sas_commitment_mismatch_aborts_before_displaying_code_and_closes_window() {
    let rogue_dir = secure_temp_dir();
    let tgt_dir = secure_temp_dir();
    let rogue_node = OfoNode::open(rogue_dir.path(), NodeMode::Controller).unwrap();
    let tgt_node = Arc::new(OfoNode::open(tgt_dir.path(), NodeMode::Target).unwrap());

    let sas_hook_called = Arc::new(AtomicBool::new(false));
    let hook_flag = Arc::clone(&sas_hook_called);

    let coord = Arc::new(
        PairingCoordinator::new(Arc::clone(&tgt_node)).with_sas_hook(Arc::new(FnSasApproval(
            move |_: &str, _: &str| {
                hook_flag.store(true, Ordering::SeqCst);
                true
            },
        ))),
    );
    let rt = Arc::new(
        OfoNodeRuntime::builder(Arc::clone(&tgt_node))
            .with_pairing_handler(Arc::clone(&coord) as _)
            .build(),
    );
    let listener = TargetTcpListener::bind(rt, IpAddr::V4(Ipv4Addr::LOCALHOST), Some(0))
        .await
        .unwrap()
        .with_pairing_coordinator(Arc::clone(&coord));
    let addr = listener.local_addr();
    let (tx, rx) = watch::channel(false);
    let srv_task = tokio::spawn(listener.serve(rx));

    coord.arm_window(HandshakePattern::Xx, 90).unwrap();

    // Complete Noise_XX manually, commit with `r_c = [0x11; 32]`, then reveal `r_c_forged = [0x22; 32]`.
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let preamble = Preamble::new(HandshakePattern::Xx).to_bytes();
    stream.write_all(&preamble).await.unwrap();

    let mut hs = snow::Builder::new(HandshakePattern::Xx.noise_params())
        .prologue(&preamble)
        .unwrap()
        .local_private_key(rogue_node.identity().private_key())
        .unwrap()
        .build_initiator()
        .unwrap();

    let mut framed_raw = Framed::new(stream, wire_length_codec());
    let mut buf = [0u8; 128];
    let mut scratch = [0u8; 128];

    let l1 = hs.write_message(&[], &mut buf).unwrap();
    framed_raw
        .send(Bytes::copy_from_slice(&buf[..l1]))
        .await
        .unwrap();

    let msg2 = framed_raw.next().await.unwrap().unwrap();
    hs.read_message(&msg2, &mut scratch).unwrap();
    let s_t: [u8; 32] = hs.get_remote_static().unwrap().try_into().unwrap();

    let l3 = hs.write_message(&[], &mut buf).unwrap();
    framed_raw
        .send(Bytes::copy_from_slice(&buf[..l3]))
        .await
        .unwrap();

    let transport = hs.into_transport_mode().unwrap();
    let mut framed = upgrade_to_noise_framed(framed_raw, transport);

    let commit = derive_sas_commit(rogue_node.identity().public_key(), &s_t, &[0x11; 32]);
    framed
        .send(pb::Frame {
            freshness_token: None,
            body: Some(pb::frame::Body::SasCommit(pb::SasCommit {
                commit: commit.to_vec(),
            })),
        })
        .await
        .unwrap();

    let reveal_t = framed.next().await.unwrap().unwrap();
    assert!(matches!(
        reveal_t.body,
        Some(pb::frame::Body::SasRevealTarget(_))
    ));

    // Reveal a DIFFERENT nonce `[0x22; 32]` that breaks the commitment!
    framed
        .send(pb::Frame {
            freshness_token: None,
            body: Some(pb::frame::Body::SasRevealController(
                pb::SasRevealController {
                    nonce: vec![0x22; 32],
                },
            )),
        })
        .await
        .unwrap();

    // Target must abort immediately (EOF), never call SAS approval hook, save zero trust, and close window!
    let aborted = framed.next().await;
    assert!(
        aborted.is_none(),
        "expected immediate abort on SAS mismatch"
    );
    assert!(
        !sas_hook_called.load(Ordering::SeqCst),
        "Target must never display SAS code when commitment verification fails"
    );
    assert!(!coord.is_pairing_open());
    assert!(
        tgt_node
            .target_db()
            .unwrap()
            .list_paired_controllers(true)
            .unwrap()
            .is_empty()
    );

    let _ = tx.send(true);
    srv_task.await.unwrap().unwrap();
}

#[tokio::test]
async fn single_flight_rejects_second_socket_and_enforces_mode_lock_and_90s_expiry() {
    let ctrl1_dir = secure_temp_dir();
    let ctrl2_dir = secure_temp_dir();
    let tgt_dir = secure_temp_dir();

    let ctrl1 = Arc::new(OfoNode::open(ctrl1_dir.path(), NodeMode::Controller).unwrap());
    let _ctrl2 = OfoNode::open(ctrl2_dir.path(), NodeMode::Controller).unwrap();
    let tgt_node = Arc::new(OfoNode::open(tgt_dir.path(), NodeMode::Target).unwrap());

    let clock = Arc::new(ManualClockSource::new(50_000));
    let coord = Arc::new(
        PairingCoordinator::new(Arc::clone(&tgt_node)).with_clock(Arc::clone(&clock) as _),
    );
    let rt = Arc::new(
        OfoNodeRuntime::builder(Arc::clone(&tgt_node))
            .with_pairing_handler(Arc::clone(&coord) as _)
            .build(),
    );
    let listener = TargetTcpListener::bind(rt, IpAddr::V4(Ipv4Addr::LOCALHOST), Some(0))
        .await
        .unwrap()
        .with_pairing_coordinator(Arc::clone(&coord));
    let addr = listener.local_addr();
    let (tx, rx) = watch::channel(false);
    let srv_task = tokio::spawn(listener.serve(rx));

    // 1. Single-flight check: hold 1st attempt at SAS confirmation, verify 2nd concurrent socket is dropped (0 bytes).
    coord.arm_window(HandshakePattern::Xx, 90).unwrap();
    let sas_ready = Arc::new(Notify::new());
    let proceed_ctrl = Arc::new(Notify::new());
    let sas_ready_c = Arc::clone(&sas_ready);
    let proceed_ctrl_c = Arc::clone(&proceed_ctrl);
    let ctrl1_task = {
        let c1 = Arc::clone(&ctrl1);
        tokio::spawn(async move {
            pair_with_short_code(&c1, addr, "target", move |_, _| async move {
                sas_ready_c.notify_one();
                proceed_ctrl_c.notified().await;
                true
            })
            .await
        })
    };

    sas_ready.notified().await;

    // 2nd concurrent socket sends `Noise_XX` preamble while 1st attempt holds the window -> 0 bytes returned!
    {
        let mut second = TcpStream::connect(addr).await.unwrap();
        second
            .write_all(&Preamble::new(HandshakePattern::Xx).to_bytes())
            .await
            .unwrap();
        let mut reply = Vec::new();
        let _ = second.read_to_end(&mut reply).await;
        assert!(
            reply.is_empty(),
            "2nd concurrent pairing socket must be silently dropped with 0 bytes"
        );
    }

    // Complete 1st attempt via Target Admin `confirm_pending_sas(true)`!
    // Wait briefly until Target reaches `pending_sas`.
    for _ in 0..20 {
        if coord.pending_sas().is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(coord.pending_sas().is_some());
    coord.confirm_pending_sas(true).unwrap();
    proceed_ctrl.notify_one();

    let first_outcome = ctrl1_task.await.unwrap().unwrap();
    assert_eq!(&first_outcome.peer_node_id, tgt_node.identity().node_id());
    assert!(!coord.is_pairing_open());

    // 2. Mode-lock check: arm `qr` (`XxPsk3`), send `short_code` (`Xx`) -> silently dropped AND closes window!
    coord.arm_window(HandshakePattern::XxPsk3, 90).unwrap();
    assert!(coord.is_pairing_open());
    {
        let mut wrong_mode = TcpStream::connect(addr).await.unwrap();
        wrong_mode
            .write_all(&Preamble::new(HandshakePattern::Xx).to_bytes())
            .await
            .unwrap();
        let mut reply = Vec::new();
        let _ = wrong_mode.read_to_end(&mut reply).await;
        assert!(reply.is_empty());
    }
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(
        !coord.is_pairing_open(),
        "pattern mismatch must close Pairing Mode immediately"
    );

    // 3. 90 s sleep-counting (`CLOCK_BOOTTIME`) window expiry check.
    coord.arm_window(HandshakePattern::Xx, 90).unwrap();
    assert!(coord.is_pairing_open());
    clock.advance(90_001);
    assert!(!coord.is_pairing_open());
    {
        let mut expired_sock = TcpStream::connect(addr).await.unwrap();
        expired_sock
            .write_all(&Preamble::new(HandshakePattern::Xx).to_bytes())
            .await
            .unwrap();
        let mut reply = Vec::new();
        let _ = expired_sock.read_to_end(&mut reply).await;
        assert!(reply.is_empty());
    }

    let _ = tx.send(true);
    srv_task.await.unwrap().unwrap();
}

#[tokio::test]
async fn qr_xxpsk3_pairs_without_downgrade_and_blocks_wrong_key_or_wrong_psk() {
    let ctrl_dir = secure_temp_dir();
    let tgt_dir = secure_temp_dir();
    let mitm_dir = secure_temp_dir();

    let ctrl_node = OfoNode::open(ctrl_dir.path(), NodeMode::Controller).unwrap();
    let tgt_node = Arc::new(OfoNode::open(tgt_dir.path(), NodeMode::Target).unwrap());
    let mitm_node = Arc::new(OfoNode::open(mitm_dir.path(), NodeMode::Target).unwrap());

    let coord = Arc::new(PairingCoordinator::new(Arc::clone(&tgt_node)));
    let rt = Arc::new(
        OfoNodeRuntime::builder(Arc::clone(&tgt_node))
            .with_pairing_handler(Arc::clone(&coord) as _)
            .build(),
    );
    let listener = TargetTcpListener::bind(rt, IpAddr::V4(Ipv4Addr::LOCALHOST), Some(0))
        .await
        .unwrap()
        .with_pairing_coordinator(Arc::clone(&coord));
    let real_addr = listener.local_addr();
    let (tx, rx) = watch::channel(false);
    let srv_task = tokio::spawn(listener.serve(rx));

    // Set up an active MITM Target listener with a DIFFERENT static key to test pre-Msg-3 static key check.
    let mitm_coord = Arc::new(PairingCoordinator::new(Arc::clone(&mitm_node)));
    let mitm_rt = Arc::new(
        OfoNodeRuntime::builder(Arc::clone(&mitm_node))
            .with_pairing_handler(Arc::clone(&mitm_coord) as _)
            .build(),
    );
    let mitm_listener = TargetTcpListener::bind(mitm_rt, IpAddr::V4(Ipv4Addr::LOCALHOST), Some(0))
        .await
        .unwrap()
        .with_pairing_coordinator(Arc::clone(&mitm_coord));
    let mitm_addr = mitm_listener.local_addr();
    let (mitm_tx, mitm_rx) = watch::channel(false);
    let mitm_task = tokio::spawn(mitm_listener.serve(mitm_rx));

    // 1. Arm QR Pairing Mode on real Target and round-trip QR JSON payload.
    let (info, _) = coord.arm_window(HandshakePattern::XxPsk3, 90).unwrap();
    let qr_json = info.qr_payload.expect("qr mode must return QR JSON");
    let scanned_qr = QrPairingPayload::decode_compact(&qr_json).unwrap();

    // 2. MITM intercepts connection on `mitm_addr` (even armed in XXpsk3): Controller verifies `s_T`
    //    after Msg 2 and aborts BEFORE sending Msg 3!
    mitm_coord.arm_window(HandshakePattern::XxPsk3, 90).unwrap();
    let mitm_err = pair_with_qr(&ctrl_node, &scanned_qr, Some(mitm_addr), "mitm")
        .await
        .unwrap_err();
    assert!(
        mitm_err.to_string().contains("static key"),
        "expected static-key mismatch abort before Msg 3, got {mitm_err:?}"
    );
    assert!(
        ctrl_node
            .controller_db()
            .unwrap()
            .list_peers(true)
            .unwrap()
            .is_empty()
    );
    assert!(
        mitm_node
            .target_db()
            .unwrap()
            .list_paired_controllers(true)
            .unwrap()
            .is_empty(),
        "MITM Target must never receive Msg 3 or Controller identity"
    );

    // 3. Wrong PSK against real Target fails Msg 3 verification and closes real Target's single-shot window.
    let mut bad_psk_qr = scanned_qr.clone();
    bad_psk_qr.psk = Zeroizing::new([0xEE; 32]);
    assert!(
        pair_with_qr(&ctrl_node, &bad_psk_qr, Some(real_addr), "real")
            .await
            .is_err()
    );
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(!coord.is_pairing_open());
    assert!(
        tgt_node
            .target_db()
            .unwrap()
            .list_paired_controllers(true)
            .unwrap()
            .is_empty()
    );

    // 4. Re-arm fresh QR on real Target -> honest `pair_with_qr` succeeds and enables `Noise_IK`!
    let (info2, _) = coord.arm_window(HandshakePattern::XxPsk3, 90).unwrap();
    let valid_qr = QrPairingPayload::decode_compact(&info2.qr_payload.unwrap()).unwrap();
    let outcome = pair_with_qr(&ctrl_node, &valid_qr, None, "studio-desktop")
        .await
        .unwrap();
    assert_eq!(&outcome.peer_node_id, tgt_node.identity().node_id());
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(!coord.is_pairing_open());

    // Default deny-all on Target + working `Noise_IK` session.
    assert!(
        tgt_node
            .target_db()
            .unwrap()
            .list_controller_grants(Some(ctrl_node.identity().node_id()))
            .unwrap()
            .is_empty()
    );
    let (mut ik_sess, _) =
        ControllerSession::open(&ctrl_node, tgt_node.identity().node_id(), real_addr, None)
            .await
            .unwrap();
    ik_sess.send_keepalive().await.unwrap();

    let _ = mitm_tx.send(true);
    let _ = tx.send(true);
    mitm_task.await.unwrap().unwrap();
    srv_task.await.unwrap().unwrap();
}
