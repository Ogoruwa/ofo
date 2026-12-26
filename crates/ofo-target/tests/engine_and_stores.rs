use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use ofo_catalog::{CapabilityId, Tier};
use ofo_proto::{PROTOCOL_VERSION, pb};
use ofo_target::{
    AdapterRegistry, AllowlistConfig, ConfirmationError, ConfirmationStore, ControllerGrant,
    FILE_REF_TTL_MS, FileIdentity, FileRefError, FileRefStore, FolderEntry, ManualClock, OtpError,
    OtpVerifier, PendingStep, ProcessExecutor, StaticPolkitChecker, TargetEngine, TargetPolicy,
    TargetResponse,
};
use tempfile::TempDir;

fn make_cmd(
    id_byte: u8,
    target_id: [u8; 32],
    token: &[u8],
    cap: &str,
    args: Vec<pb::Arg>,
    dry_run: bool,
) -> pb::Command {
    pb::Command {
        meta: Some(pb::RequestMeta {
            id: vec![id_byte; 16],
            protocol_version: u32::from(PROTOCOL_VERSION),
            target_node: target_id.to_vec(),
            freshness_token: token.to_vec(),
            user_id: String::new(),
            auth_method: pb::AuthMethod::DeviceUnlock as i32,
            origin: pb::Origin::Text as i32,
            issued_at_unix_ms: 1_798_156_800_000,
            dry_run,
        }),
        batch_id: None,
        capability: cap.into(),
        args,
    }
}

#[test]
fn file_ref_store_enforces_single_use_ttl_inode_check_and_directory_rejection() {
    let dir = TempDir::new().unwrap();
    let allowed_dir = dir.path().join("allowed");
    let other_dir = dir.path().join("outside");
    fs::create_dir_all(&allowed_dir).unwrap();
    fs::create_dir_all(&other_dir).unwrap();

    let file_path = allowed_dir.join("report.txt");
    fs::write(&file_path, b"confidential").unwrap();
    let canon_file = fs::canonicalize(&file_path).unwrap();
    let identity = FileIdentity::from_regular_file_no_follow(&canon_file).unwrap();

    // Directories must be rejected by `FileIdentity::from_regular_file_no_follow`.
    assert_eq!(
        FileIdentity::from_regular_file_no_follow(&allowed_dir).unwrap_err(),
        FileRefError::DirectoryNotAllowed
    );

    let ctrl_a = [0x11; 32];
    let ctrl_b = [0x22; 32];
    let mut store = FileRefStore::new();
    let tok = store
        .issue(ctrl_a, canon_file.clone(), identity, 10_000)
        .unwrap();

    // Wrong controller cannot peek or consume `tok`.
    assert_eq!(
        store
            .peek_valid(&ctrl_b, &tok, 10_500, std::slice::from_ref(&allowed_dir))
            .unwrap_err(),
        FileRefError::NotFound
    );

    // Separate allowlist check: `other_dir` does not permit `canon_file`.
    assert_eq!(
        store
            .peek_valid(&ctrl_a, &tok, 10_500, std::slice::from_ref(&other_dir))
            .unwrap_err(),
        FileRefError::OutsideAllowlist
    );

    // Expired token (> 5 min sleep-counting TTL) is rejected.
    assert_eq!(
        store
            .peek_valid(
                &ctrl_a,
                &tok,
                10_000 + FILE_REF_TTL_MS + 1,
                std::slice::from_ref(&allowed_dir),
            )
            .unwrap_err(),
        FileRefError::Expired
    );

    // Fresh token detects inode replacement before consumption.
    let tok2 = store
        .issue(ctrl_a, canon_file.clone(), identity, 20_000)
        .unwrap();
    fs::remove_file(&file_path).unwrap();
    fs::write(&file_path, b"replaced").unwrap();
    assert_eq!(
        store
            .consume_and_validate(&ctrl_a, &tok2, 20_100, std::slice::from_ref(&allowed_dir))
            .unwrap_err(),
        FileRefError::IdentityMismatch
    );

    // Single-use: once consumed, a second consume fails with NotFound.
    let canon_new = fs::canonicalize(&file_path).unwrap();
    let id_new = FileIdentity::from_regular_file_no_follow(&canon_new).unwrap();
    let tok3 = store.issue(ctrl_a, canon_new, id_new, 30_000).unwrap();
    assert!(
        store
            .consume_and_validate(&ctrl_a, &tok3, 30_100, std::slice::from_ref(&allowed_dir))
            .is_ok()
    );
    assert_eq!(
        store
            .consume_and_validate(&ctrl_a, &tok3, 30_200, std::slice::from_ref(&allowed_dir))
            .unwrap_err(),
        FileRefError::NotFound
    );
}

#[test]
fn confirmation_store_enforces_3_per_controller_cap_and_sender_binding() {
    let mut store = ConfirmationStore::new();
    let ctrl_a = [0xAA; 32];
    let ctrl_b = [0xBB; 32];

    let mut ids = Vec::new();
    for i in 0..3u8 {
        let p = store
            .insert(
                ctrl_a,
                vec![i; 16],
                None,
                pb::ChallengeKind::Confirm,
                Tier::Disruptive,
                true,
                20_000,
                true,
                vec![PendingStep {
                    capability: "app.close".into(),
                    args: Vec::new(),
                }],
                1_000,
            )
            .unwrap();
        ids.push(p.challenge_id);
    }

    // 4th pending challenge for `ctrl_a` is rejected, while `ctrl_b` has its own independent quota.
    let fourth = store.insert(
        ctrl_a,
        vec![9; 16],
        None,
        pb::ChallengeKind::Confirm,
        Tier::Disruptive,
        true,
        20_000,
        true,
        Vec::new(),
        1_000,
    );
    assert_eq!(fourth.unwrap_err(), ConfirmationError::TooManyPending);
    assert!(
        store
            .insert(
                ctrl_b,
                vec![8; 16],
                None,
                pb::ChallengeKind::Confirm,
                Tier::Disruptive,
                true,
                20_000,
                true,
                Vec::new(),
                1_000,
            )
            .is_ok()
    );

    // Wrong controller cannot take `ctrl_a`'s challenge.
    assert_eq!(
        store.take(&ctrl_b, &ids[0], 2_000).unwrap_err(),
        ConfirmationError::NotFound
    );
    assert!(store.take(&ctrl_a, &ids[0], 2_000).is_ok());
}

#[tokio::test]
async fn target_engine_enforces_dedup_tier3_otp_lockout_and_plan_execution() {
    struct MockOtpVerifier {
        failures: AtomicU32,
    }
    impl OtpVerifier for MockOtpVerifier {
        fn verify_standard_otp(&self, _controller: &[u8; 32], otp: &str) -> Result<(), OtpError> {
            if self.failures.load(Ordering::SeqCst) >= 5 {
                return Err(OtpError::LockedOut);
            }
            if otp == "123456" {
                self.failures.store(0, Ordering::SeqCst);
                Ok(())
            } else {
                self.failures.fetch_add(1, Ordering::SeqCst);
                Err(OtpError::BadOtp)
            }
        }
        fn verify_elevated_otp(&self, _controller: &[u8; 32], _otp: &str) -> Result<(), OtpError> {
            Err(OtpError::Unavailable)
        }
    }

    let tmp = TempDir::new().unwrap();
    let delete_dir = tmp.path().join("deletable");
    fs::create_dir_all(&delete_dir).unwrap();
    let target_file = delete_dir.join("obsolete.log");
    fs::write(&target_file, b"old logs").unwrap();

    let target_id = [0x99; 32];
    let ctrl_id = [0x44; 32];
    let clock = Arc::new(ManualClock::new(50_000));

    let allowlists = Arc::new(AllowlistConfig {
        search_folders: vec![FolderEntry {
            id: "deletable".into(),
            label: "Deletable".into(),
            path: delete_dir.clone(),
        }],
        delete_dirs: vec![delete_dir],
        ..Default::default()
    });
    let adapters = AdapterRegistry::new(
        ProcessExecutor::new(),
        allowlists,
        Arc::new(StaticPolkitChecker(false)),
    );

    let mut policy = TargetPolicy::new();
    policy.set_grant(
        ctrl_id,
        ControllerGrant {
            max_tier: Tier::Destructive,
            allowed_capabilities: [
                CapabilityId::DeviceBattery,
                CapabilityId::DeviceStatus,
                CapabilityId::FilesSearch,
                CapabilityId::FilesDelete,
            ]
            .into_iter()
            .collect(),
            allow_kill: false,
        },
    );

    let engine = TargetEngine::new(target_id, adapters)
        .with_clock(Arc::clone(&clock) as _)
        .with_policy(policy)
        .with_otp_verifier(Arc::new(MockOtpVerifier {
            failures: AtomicU32::new(0),
        }));

    let tok = engine.issue_freshness_token(ctrl_id).unwrap();

    // 1. Dedup: running the same `command_id` twice returns the cached `Result` without re-executing.
    let cmd1 = make_cmd(1, target_id, &tok, "device.status", Vec::new(), true);
    let r1 = engine.handle_command(ctrl_id, cmd1.clone()).await;
    let r2 = engine.handle_command(ctrl_id, cmd1).await;
    assert!(matches!(r1, TargetResponse::Result(ref res) if res.status == pb::Status::Ok as i32));
    assert_eq!(r1, r2);

    // 2. Plan execution: sequential multi-step `Plan` succeeds.
    let plan = pb::Plan {
        meta: Some(pb::RequestMeta {
            id: vec![2; 16],
            protocol_version: u32::from(PROTOCOL_VERSION),
            target_node: target_id.to_vec(),
            freshness_token: tok.to_vec(),
            user_id: String::new(),
            auth_method: pb::AuthMethod::DeviceUnlock as i32,
            origin: pb::Origin::Text as i32,
            issued_at_unix_ms: 1_798_156_800_000,
            dry_run: true,
        }),
        steps: vec![
            pb::Step {
                capability: "device.battery".into(),
                args: Vec::new(),
            },
            pb::Step {
                capability: "device.status".into(),
                args: Vec::new(),
            },
        ],
    };
    let plan_resp = engine.handle_plan(ctrl_id, plan).await;
    assert!(
        matches!(plan_resp, TargetResponse::Result(ref res) if res.status == pb::Status::Ok as i32)
    );

    // 3. Tier 3 `files.delete` requires `files.search` `file_ref` + `OtpStandard`, and locks out after 5 failures.
    let search_resp = engine
        .handle_command(
            ctrl_id,
            make_cmd(
                3,
                target_id,
                &tok,
                "files.search",
                vec![
                    pb::Arg {
                        name: "query".into(),
                        value: Some(pb::arg::Value::StringValue("obsolete".into())),
                    },
                    pb::Arg {
                        name: "limit".into(),
                        value: Some(pb::arg::Value::IntValue(10)),
                    },
                ],
                false,
            ),
        )
        .await;
    let file_ref = match search_resp {
        TargetResponse::Result(res) => res.files[0].file_ref.clone(),
        other => panic!("expected files.search Result, got {other:?}"),
    };

    for i in 0..5u8 {
        let ch_resp = engine
            .handle_command(
                ctrl_id,
                make_cmd(
                    10 + i,
                    target_id,
                    &tok,
                    "files.delete",
                    vec![pb::Arg {
                        name: "file_ref".into(),
                        value: Some(pb::arg::Value::BytesValue(file_ref.clone())),
                    }],
                    false,
                ),
            )
            .await;
        let challenge_id = match ch_resp {
            TargetResponse::ConfirmationRequest(req) => {
                assert_eq!(req.kind, pb::ChallengeKind::OtpStandard as i32);
                req.challenge_id
            }
            other => panic!("expected OtpStandard challenge, got {other:?}"),
        };
        let bad_resp = engine
            .handle_confirmation_reply(
                ctrl_id,
                pb::ConfirmationReply {
                    challenge_id,
                    approved: true,
                    otp: Some("000000".into()),
                },
            )
            .await;
        assert!(matches!(
            bad_resp,
            TargetResponse::Error(ref e) if e.code == pb::ErrorCode::BadOtp as i32
        ));
    }

    // 6th attempt returns `LockedOut` even with the right OTP!
    let ch_locked = engine
        .handle_command(
            ctrl_id,
            make_cmd(
                20,
                target_id,
                &tok,
                "files.delete",
                vec![pb::Arg {
                    name: "file_ref".into(),
                    value: Some(pb::arg::Value::BytesValue(file_ref)),
                }],
                false,
            ),
        )
        .await;
    let cid_locked = match ch_locked {
        TargetResponse::ConfirmationRequest(req) => req.challenge_id,
        other => panic!("expected challenge, got {other:?}"),
    };
    let locked_resp = engine
        .handle_confirmation_reply(
            ctrl_id,
            pb::ConfirmationReply {
                challenge_id: cid_locked,
                approved: true,
                otp: Some("123456".into()),
            },
        )
        .await;
    assert!(matches!(
        locked_resp,
        TargetResponse::Error(ref e) if e.code == pb::ErrorCode::LockedOut as i32
    ));
    assert!(
        target_file.exists(),
        "locked-out OTP must never delete the file"
    );
}
