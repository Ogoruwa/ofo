//! FFI contract tests: role gating, OS unlock/Tier 9 rules, Tier 2/3/4 confirmation rules,
//! profile step-up, audit role gating, surface preview isolation, and zero key leakage.

use std::sync::{Arc, Mutex};

use libofo_node::{Keystore, NodeMode, PeerRecord, check_file_mode_0600};
use ofo_catalog::Tier;
use ofo_voice::{AudioFrame, MONO_CHANNELS, SAMPLE_RATE_HZ};
use tempfile::TempDir;

use crate::api::VoicePreviewDto;
use crate::embedded::{ChallengeTarget, EmbeddedNode, PendingChallenge};
use crate::frb_generated::StreamSink;
use crate::voice::VoiceHooks;

struct MockMicCapture {
    stopped: Mutex<Vec<u64>>,
}

impl MockMicCapture {
    fn new() -> Self {
        Self {
            stopped: Mutex::new(Vec::new()),
        }
    }

    fn stopped(&self) -> Vec<u64> {
        self.stopped.lock().unwrap().clone()
    }
}

impl libofo_node::VoiceCaptureHook for MockMicCapture {
    fn start(
        &self,
        _conn_id: u64,
        _voice: Arc<tokio::sync::Mutex<libofo_node::VoiceController>>,
    ) -> Result<(), String> {
        Ok(())
    }

    fn stop(&self, conn_id: u64) {
        self.stopped.lock().unwrap().push(conn_id);
    }
}

fn temp_dir() -> TempDir {
    let dir = tempfile::tempdir().expect("temp dir");
    std::fs::set_permissions(
        dir.path(),
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )
    .expect("chmod 0700");
    dir
}

async fn start(dir: &TempDir, mode: NodeMode) -> Arc<EmbeddedNode> {
    EmbeddedNode::start(dir.path(), mode)
        .await
        .expect("embedded node start")
}

fn unlock_via_native_challenge(node: &EmbeddedNode) {
    let challenge = node.local_auth_begin().expect("local auth begin");
    assert_eq!(challenge.len(), 64);
    node.complete_local_unlock_from_native(&challenge)
        .expect("native challenge completion");
    assert!(node.local_auth_status().unlocked);
}

fn make_frame() -> AudioFrame {
    AudioFrame::from_f32(vec![0.4; 64], SAMPLE_RATE_HZ, MONO_CHANNELS).expect("audio frame")
}

#[tokio::test(flavor = "multi_thread")]
async fn controller_only_role_gating_and_audit_not_available() {
    let dir = temp_dir();
    let node = start(&dir, NodeMode::Controller).await;
    let status = node.status();
    assert_eq!(status.mode, "controller");
    assert!(status.controller_role);
    assert!(!status.target_role);
    assert_eq!(status.listen_addr, None);
    assert_eq!(status.visibility, None);
    assert!(!status.killed);
    assert_eq!(status.node_id.len(), 52);
    assert_eq!(status.node_id_hex.len(), 64);
    assert_eq!(status.short_node_id.len(), 8);
    assert!(!status.short_node_id.contains('\u{2026}'));
    assert_eq!(status.node_id_phrase.split('-').count(), 4);
    assert_eq!(
        status.node_id_hex,
        hex::encode(node.node.identity().node_id())
    );

    // Target Admin mutations fail closed and voice controller-only flows work.
    assert!(node.pair_start("short_code", "", "", "").await.is_err());
    assert!(
        node.submit_command_text("main", "shut down device")
            .await
            .is_ok()
    );

    // Controller-only Nodes explicitly report audit as NotAvailableOnControllerOnly.
    assert_eq!(
        node.list_audit(0, 10).unwrap().status,
        "NotAvailableOnControllerOnly"
    );
    assert_eq!(
        node.verify_audit_chain().status,
        "NotAvailableOnControllerOnly"
    );
    assert!(!node.verify_audit_chain().verified);
    assert_eq!(
        node.export_audit_log().unwrap().status,
        "NotAvailableOnControllerOnly"
    );

    node.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn target_only_role_gating_and_fresh_unlock_window() {
    let dir = temp_dir();
    let node = start(&dir, NodeMode::Target).await;
    let status = node.status();
    assert_eq!(status.mode, "target");
    assert!(status.target_role);
    assert!(!status.controller_role);
    assert!(status.listen_addr.is_some());
    assert!(status.visibility.is_some());
    assert!(node.list_profiles().is_err());
    assert!(
        node.submit_command_text("main", "mute audio")
            .await
            .is_err()
    );

    // Target-only Nodes must never start microphone/voice capture.
    let err = node.voice_start("main").await.unwrap_err().to_string();
    assert!(err.to_ascii_lowercase().contains("target-only"), "{err}");

    // Target Admin mutations require the fresh local unlock window.
    assert!(node.pair_start("short_code", "", "", "").await.is_err());
    assert!(node.set_visibility("discoverable").is_err());

    unlock_via_native_challenge(&node);
    let pair = node.pair_start("short_code", "", "", "").await.unwrap();
    assert_eq!(pair.role, "target");
    assert_eq!(pair.pattern, "short_code");
    assert_eq!(pair.timeout_secs, 90);
    assert!(pair.remaining_ms <= 90_000 && pair.remaining_ms > 0);
    assert!(pair.qr_payload.is_none());
    assert!(node.pair_status().active);
    node.pair_cancel().unwrap();
    assert!(!node.pair_status().active);

    let qr = node.pair_start("qr", "", "", "").await.unwrap();
    assert_eq!(qr.pattern, "qr");
    assert!(qr.qr_payload.is_some());
    assert!(qr.listen_addrs.len() <= 4);
    node.pair_cancel().unwrap();

    let vis = node.set_visibility("discoverable").unwrap();
    assert_eq!(vis.visibility.as_deref(), Some("discoverable"));
    node.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn tier2_confirmation_requires_tap_on_wake_word_or_unenrolled_voice() {
    let dir = temp_dir();
    let node = start(&dir, NodeMode::Dual).await;
    let outcome = node
        .submit_command_text("main", "shut down device")
        .await
        .unwrap();
    assert_eq!(outcome.status, "confirmation_required", "{outcome:?}");
    assert_eq!(outcome.challenge_kind.as_deref(), Some("confirm"));
    assert_eq!(outcome.tier, Some(2));
    assert_eq!(outcome.capability.as_deref(), Some("power.shutdown"));
    let challenge_id = outcome.challenge_id.clone().expect("challenge id");

    // Wake-word triggered hands-free voice confirmation is rejected.
    let refused = node
        .reply_confirmation_voice(&challenge_id, true, true, false)
        .await
        .unwrap();
    assert_eq!(refused.status, "refused");
    assert_eq!(
        refused.error_code.as_deref(),
        Some("non_voice_confirm_required")
    );

    // Un-enrolled voice without physical push-to-talk is also rejected.
    let refused = node
        .reply_confirmation_voice(&challenge_id, true, false, false)
        .await
        .unwrap();
    assert_eq!(refused.status, "refused");
    assert_eq!(
        refused.error_code.as_deref(),
        Some("non_voice_confirm_required")
    );

    // The pending confirmation survived the rejections and a physical tap is accepted,
    // dispatching through the full Target path (which fail-closes here because the polkit
    // power prerequisite is not active in the test environment).
    let dispatched = node.reply_confirmation(&challenge_id, true).await.unwrap();
    assert!(dispatched.dispatch_attempted, "{dispatched:?}");
    assert_ne!(dispatched.status, "ok", "{dispatched:?}");
    assert!(dispatched.dispatch_attempted);

    // A physical push-to-talk voice reply is accepted when enrolled; rejecting cancels.
    node.set_voice_enrolled_for_test(true);
    let confirm2 = node
        .submit_command_text("main", "shut down device")
        .await
        .unwrap();
    assert_eq!(confirm2.status, "confirmation_required");
    let ptt = node
        .reply_confirmation_voice(confirm2.challenge_id.as_deref().unwrap(), false, true, true)
        .await
        .unwrap();
    assert_eq!(ptt.status, "cancelled", "{ptt:?}");
    assert!(
        node.reply_confirmation("00000000000000000000000000000000", true)
            .await
            .is_err()
    );

    node.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn tier4_elevated_requires_unlock_and_never_accepts_otp_in_ofod() {
    let dir = temp_dir();
    let node = start(&dir, NodeMode::Dual).await;

    let locked = node
        .submit_command_text("main", "install package demo")
        .await
        .unwrap();
    assert_eq!(locked.status, "needs_unlock", "{locked:?}");
    assert!(locked.fresh_unlock_required);
    assert!(locked.otp_required);
    assert_eq!(locked.tier, Some(4));
    assert_eq!(locked.capability.as_deref(), Some("pkg.install"));

    // Granting the local owner explicit Tier 4 self policy allows the Target to reach the
    // Elevated-OTP challenge stage (which the embedded runtime must always refuse).
    node.node
        .target_db()
        .unwrap()
        .set_controller_grant(
            &node.self_id(),
            "pkg.install",
            libofo_node::GrantPolicy::Verify,
            1,
        )
        .unwrap();
    node.handler.sync_policy_from_db();
    unlock_via_native_challenge(&node);
    let outcome = node
        .submit_command_text("main", "install package demo")
        .await
        .unwrap();
    assert_ne!(outcome.status, "ok", "{outcome:?}");
    assert_eq!(outcome.tier, Some(4));
    assert!(outcome.challenge_kind.as_deref() != Some("confirm"));

    // Even if a crafted Tier 4 challenge id is presented, submit_otp refuses it and never
    // performs OTP verification in this process.
    let mut id = [0u8; 16];
    getrandom::getrandom(&mut id).unwrap();
    node.pending_challenges.lock().unwrap().insert(
        id,
        PendingChallenge {
            target: ChallengeTarget::Local,
            kind: ofo_proto::pb::ChallengeKind::OtpElevated,
        },
    );
    let refused = node
        .submit_otp(&hex::encode(id), b"123456".to_vec())
        .await
        .unwrap();
    assert_eq!(refused.status, "refused");
    assert_eq!(
        refused.error_code.as_deref(),
        Some("elevated_runner_required")
    );
    assert_eq!(refused.tier, Some(4));
    node.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn tier9_remote_kill_requires_unlock_no_otp_and_local_halt_unrestricted() {
    let dir = temp_dir();
    let node = start(&dir, NodeMode::Controller).await;
    let cdb = node.node.controller_db().expect("controller db");
    cdb.upsert_peer(&PeerRecord {
        node_id: [0x22u8; 32],
        display_id: "peer-display-id-000000000000000000000000000000000000000000000000".into(),
        name: "laptop".into(),
        static_pubkey: [0x33u8; 32],
        paired_at_unix_ms: 1,
        revoked: false,
        version: String::new(),
        platform: String::new(),
    })
    .unwrap();
    let kill = node.trigger_kill("laptop").await.unwrap();
    assert_eq!(kill.status, "needs_unlock", "{kill:?}");
    assert!(kill.fresh_unlock_required);
    assert!(
        !kill.otp_required,
        "remote Tier 9 Kill must not request OTP"
    );
    assert_eq!(kill.tier, Some(u32::from(Tier::Kill.as_u8())));
    assert!(
        kill.message.to_ascii_lowercase().contains("unlock"),
        "{}",
        kill.message
    );

    // Local Halt requires neither unlock nor OTP.
    assert!(node.needs_unlock());
    let halt = node.trigger_local_halt_core();
    assert_eq!(halt.status, "ok");
    assert_eq!(halt.result_status.as_deref(), Some("killed"));
    assert!(!halt.fresh_unlock_required);
    assert!(!halt.otp_required);
    assert!(halt.message.contains("stopped"));
    node.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn dual_local_halt_latches_kill_and_admin_clear_requires_unlock() {
    let dir = temp_dir();
    let node = start(&dir, NodeMode::Dual).await;
    assert!(!node.status().killed);
    assert!(node.needs_unlock());

    let halt = node.trigger_local_halt_core();
    assert_eq!(halt.status, "ok");
    assert!(node.status().killed);
    assert!(
        node.pair_start("short_code", "", "", "").await.is_err(),
        "local halt locks the fresh unlock window"
    );

    assert!(node.clear_kill().is_err());
    unlock_via_native_challenge(&node);
    let cleared = node.clear_kill().unwrap();
    assert!(!cleared.killed);
    node.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn profiles_owner_elevation_requires_step_up_os_auth() {
    let dir = temp_dir();
    let node = start(&dir, NodeMode::Controller).await;
    assert!(node.list_profiles().unwrap().is_empty());

    // Bootstrap the first Owner without step-up; subsequent elevation requires OS unlock.
    let owner = node.upsert_profile("p1", "Ada", "owner").unwrap();
    assert!(owner.active);
    let member = node.upsert_profile("p2", "Chidi", "member").unwrap();
    assert!(!member.active);

    node.select_profile("p2").unwrap();
    assert!(node.select_profile("p1").is_err());

    unlock_via_native_challenge(&node);
    assert!(node.select_profile("p1").unwrap().active);
    node.local_auth_lock().unwrap();
    assert!(node.delete_profile("p2").is_err());
    assert!(node.upsert_profile("p2", "Chidi", "owner").is_err());

    unlock_via_native_challenge(&node);
    assert_eq!(node.delete_profile("p2").unwrap().len(), 1);
    assert_eq!(node.list_profiles().unwrap()[0].role, "owner");
    node.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn preview_streams_are_surface_scoped_and_voice_lifecycle_gated() {
    let dir = temp_dir();
    let node = start(&dir, NodeMode::Dual).await;
    let mic = Arc::new(MockMicCapture::new());
    node.install_voice_hooks(VoiceHooks {
        capture: Some(mic.clone()),
        processor: None,
    });

    let sink_a = StreamSink::<VoicePreviewDto>::deserialize("0".to_owned());
    let sink_b = StreamSink::<VoicePreviewDto>::deserialize("0".to_owned());
    node.voice_subscribe_preview("alpha", sink_a).await.unwrap();
    node.voice_subscribe_preview("beta", sink_b).await.unwrap();
    assert!(node.voice_preview_is_subscribed("alpha"));
    assert!(node.voice_preview_is_subscribed("beta"));

    let conn_a = node.voice_conn_for_surface("alpha");
    let conn_b = node.voice_conn_for_surface("beta");
    assert_ne!(conn_a, conn_b);
    {
        let vc = node.voice.lock().await;
        assert!(vc.has_session(conn_a));
        assert!(vc.has_session(conn_b));
    }

    // Unsubscribing one surface drops only its ephemeral preview channel.
    node.voice_unsubscribe_preview("alpha").await.unwrap();
    assert!(!node.voice_preview_is_subscribed("alpha"));
    assert!(node.voice_preview_is_subscribed("beta"));
    {
        let vc = node.voice.lock().await;
        assert!(!vc.has_session(conn_a));
        assert!(vc.has_session(conn_b));
    }

    // Push-to-talk lifecycle works with in-process capture and clears buffers on failure.
    let started = node.voice_start("main").await.unwrap();
    assert!(started.mic_active);
    assert!(!started.processing);
    let conn = node.voice_conn_for_surface("main");
    node.voice
        .lock()
        .await
        .push_audio_frame(conn, make_frame())
        .unwrap();
    let stopped = node.voice_stop().await.unwrap();
    assert!(!stopped.mic_active);
    assert!(!stopped.processing);
    assert!(mic.stopped().contains(&conn));

    node.voice_start("main").await.unwrap();
    let cancelled = node.voice_cancel().await.unwrap();
    assert_eq!(cancelled.surface_id, "main");
    node.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn status_and_dtos_never_leak_private_key_material() {
    let dir = temp_dir();
    let node = start(&dir, NodeMode::Dual).await;
    let private_hex = hex::encode(node.node.identity().private_key());
    let status = node.status();
    let rendered = format!("{status:?}");
    assert!(!rendered.contains(&private_hex));
    assert!(
        !rendered.contains(
            &node
                .node
                .identity()
                .private_key()
                .iter()
                .map(|b| b.to_string())
                .collect::<Vec<_>>()
                .join(",")
        )
    );
    assert_eq!(
        status.node_id_hex,
        hex::encode(node.node.identity().node_id())
    );
    let key_path = Keystore::for_data_dir(dir.path()).key_path().to_path_buf();
    assert!(key_path.exists());
    check_file_mode_0600(&key_path).expect("private key file must be 0600");

    let peers = node.list_peers().unwrap();
    for peer in &peers {
        let rendered = format!("{peer:?}");
        assert!(!rendered.contains(&private_hex));
    }
    node.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn pairing_deadline_is_sleep_counting_and_cancel_closes_immediately() {
    let dir = temp_dir();
    let node = start(&dir, NodeMode::Target).await;
    unlock_via_native_challenge(&node);
    let started = node.pair_start("qr", "", "", "").await.unwrap();
    assert_eq!(started.remaining_ms, 90_000);
    let qr_payload = started.qr_payload.expect("qr payload");
    assert!(qr_payload.starts_with("ofo:1:"));

    let status = node.pair_status();
    assert!(status.active);
    assert!(status.remaining_ms <= 90_000);
    node.pair_cancel().unwrap();
    let closed = node.pair_status();
    assert!(!closed.active);
    assert_eq!(closed.remaining_ms, 0);
    node.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn controller_and_target_pair_via_short_code_loopback_with_sas_confirmation() {
    let target_dir = temp_dir();
    let controller_dir = temp_dir();
    let target = start(&target_dir, NodeMode::Target).await;
    let controller = start(&controller_dir, NodeMode::Controller).await;

    unlock_via_native_challenge(&target);
    let started = target.pair_start("short_code", "", "", "").await.unwrap();
    assert_eq!(started.pattern, "short_code");
    let listen = target.status().listen_addr.expect("listen addr");
    let port = listen.rsplit(':').next().unwrap().to_owned();
    let addr = format!("127.0.0.1:{port}");

    let controller_start = controller
        .pair_start("short_code", "target-box", &addr, "")
        .await
        .unwrap();
    assert_eq!(controller_start.role, "controller");

    let mut both_pending = false;
    for _ in 0..100 {
        let target_status = target.pair_status();
        let controller_status = controller.pair_status();
        if target_status.pending_sas && controller_status.pending_sas {
            assert_eq!(target_status.sas_code, controller_status.sas_code);
            let code = target_status.sas_code.unwrap();
            assert_eq!(code.len(), 6);
            assert!(code.chars().all(|c| c.is_ascii_digit()));
            both_pending = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(
        both_pending,
        "SAS confirmation never appeared on both sides"
    );

    target.pair_confirm(true).unwrap();
    controller.pair_confirm(true).unwrap();

    let mut paired = false;
    for _ in 0..150 {
        let target_peers = target.list_peers().unwrap();
        let controller_peers = controller.list_peers().unwrap();
        if !target_peers.is_empty() && !controller_peers.is_empty() {
            assert_eq!(target_peers[0].role, "controller");
            assert_eq!(controller_peers[0].role, "target");
            assert_eq!(target_peers[0].node_id_hex, controller.status().node_id_hex);
            assert_eq!(controller_peers[0].node_id_hex, target.status().node_id_hex);
            paired = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(paired, "pairing did not complete on both sides");
    target.stop();
    controller.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn controller_pairs_via_qr_payload_loopback() {
    let target_dir = temp_dir();
    let controller_dir = temp_dir();
    let target = start(&target_dir, NodeMode::Target).await;
    let controller = start(&controller_dir, NodeMode::Controller).await;

    unlock_via_native_challenge(&target);
    let started = target.pair_start("qr", "", "", "").await.unwrap();
    let qr_payload = started.qr_payload.expect("qr payload");
    let listen = target.status().listen_addr.expect("listen addr");
    let port = listen.rsplit(':').next().unwrap().to_owned();
    let addr = format!("127.0.0.1:{port}");

    controller
        .pair_start("qr", "qr-target", &addr, &qr_payload)
        .await
        .unwrap();
    let mut paired = false;
    for _ in 0..200 {
        let controller_peers = controller.list_peers().unwrap();
        if !controller_peers.is_empty() {
            assert_eq!(controller_peers[0].role, "target");
            assert_eq!(controller_peers[0].node_id_hex, target.status().node_id_hex);
            paired = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(paired, "QR pairing did not complete");
    target.stop();
    controller.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn settings_are_exposed_with_ranges_and_validated() {
    let dir = temp_dir();
    let node = start(&dir, NodeMode::Dual).await;
    let find = |list: Vec<crate::api::SettingDto>| {
        list.into_iter()
            .find(|s| s.name == "max_sessions_per_controller")
            .expect("setting listed")
    };
    let before = find(node.settings());
    assert_eq!((before.value, before.min, before.max), (4, 2, 8));
    // Changing node settings requires fresh local unlock.
    assert!(node.set_setting("max_sessions_per_controller", 3).is_err());
    unlock_via_native_challenge(&node);
    assert!(
        node.set_setting("max_sessions_per_controller", 100)
            .is_err()
    );
    let after = find(node.set_setting("max_sessions_per_controller", 3).unwrap());
    assert_eq!(after.value, 3);
    node.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn resolve_peer_display_ids_deduplicates_dual_db_entries() {
    let dir = temp_dir();
    let node = start(&dir, NodeMode::Dual).await;
    let peer_id = [0x44u8; 32];
    let display = "peer-dual-display-id-0000000000000000000000000000000000000000";
    node.node
        .controller_db()
        .expect("controller db")
        .upsert_peer(&PeerRecord {
            node_id: peer_id,
            display_id: display.into(),
            name: "Workstation".into(),
            static_pubkey: [0x55u8; 32],
            paired_at_unix_ms: 1,
            revoked: false,
            version: String::new(),
            platform: String::new(),
        })
        .unwrap();
    node.node
        .target_db()
        .expect("target db")
        .upsert_paired_controller(&libofo_node::PairedControllerRecord {
            controller_node_id: peer_id,
            display_id: display.into(),
            name: "Workstation".into(),
            static_pubkey: [0x55u8; 32],
            paired_at_unix_ms: 1,
            revoked: false,
            version: String::new(),
            platform: String::new(),
        })
        .unwrap();

    for query in [display, "Workstation", "workstation", &hex::encode(peer_id)] {
        let matches = node.resolve_peer_display_ids(query);
        assert_eq!(matches.len(), 1, "duplicate peer match for query `{query}`");
        assert_eq!(matches[0].1, peer_id);
    }
    node.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn tier3_challenge_expired_clears_pending_and_maps_semantic_error_code() {
    let dir = temp_dir();
    let node = start(&dir, NodeMode::Dual).await;
    let mut id = [0u8; 16];
    getrandom::getrandom(&mut id).unwrap();

    node.pending_challenges.lock().unwrap().insert(
        id,
        PendingChallenge {
            target: ChallengeTarget::Local,
            kind: ofo_proto::pb::ChallengeKind::OtpStandard,
        },
    );
    node.register_controller_challenge(id, "home");

    let expired = node
        .submit_otp(&hex::encode(id), b"000000".to_vec())
        .await
        .unwrap();
    assert_eq!(expired.status, "challenge_expired", "{expired:?}");
    assert_eq!(expired.error_code.as_deref(), Some("challenge_expired"));
    assert!(!expired.otp_required);
    assert!(!node.pending_challenges.lock().unwrap().contains_key(&id));
    node.stop();
}
