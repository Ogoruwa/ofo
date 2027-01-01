//! End-to-end Threat-Model Verification Suite across Controller & Target Nodes.

use std::collections::HashSet;
use std::fs;
use std::net::{IpAddr, Ipv4Addr};
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use bytes::Bytes;
use futures_util::SinkExt;
use libofo_node::{
    BoxFuture, ClockSource, CommandContext, ControllerSession, ControllerSessionConfig,
    DiscoveredEndpoint, FnSasApproval, GrantPolicy, HappyEyeballsConfig, LocalCommandHandler,
    ManualClockSource, NegativeEndpointCache, NodeError, NodeMode, OfoNode, OfoNodeRuntime,
    PairingCoordinator, TargetTcpListener, WarmDiscoveryCache, boottime_now_ms,
    open_session_happy_eyeballs, pair_with_short_code,
};
use ofo_catalog::{CapabilityId, Tier};
use ofo_proto::{HandshakePattern, PROTOCOL_VERSION, Preamble, pb, wire_length_codec};
use ofo_target::{
    AdapterRegistry, AllowlistConfig, AppEntry, ControllerGrant, DefaultPolkitChecker, ManualClock,
    ProcessExecutor, TargetEngine, TargetPolicy, TargetResponse,
};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::watch;
use tokio_util::codec::Framed;

fn secure_temp_dir() -> TempDir {
    let dir = TempDir::new().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    dir
}

fn make_cmd(
    id_byte: u8,
    target_node_id: &[u8; 32],
    capability: &str,
    args: Vec<pb::Arg>,
    dry_run: bool,
) -> pb::Command {
    pb::Command {
        meta: Some(pb::RequestMeta {
            id: vec![id_byte; 16],
            protocol_version: u32::from(PROTOCOL_VERSION),
            target_node: target_node_id.to_vec(),
            freshness_token: Vec::new(),
            user_id: String::new(),
            auth_method: pb::AuthMethod::DeviceUnlock as i32,
            origin: pb::Origin::Text as i32,
            issued_at_unix_ms: 1_798_156_800_000,
            dry_run,
        }),
        batch_id: None,
        capability: capability.into(),
        args,
    }
}

fn close_firefox_args() -> Vec<pb::Arg> {
    vec![pb::Arg {
        name: "app_id".into(),
        value: Some(pb::arg::Value::StringValue("firefox".into())),
    }]
}

struct ThreatMatrixTargetHandler {
    node: Arc<OfoNode>,
    engine: Arc<TargetEngine>,
    command_calls: AtomicUsize,
}

impl ThreatMatrixTargetHandler {
    fn actor_id(&self, ctx: &CommandContext) -> [u8; 32] {
        ctx.authenticated_source_node
            .unwrap_or(*self.node.identity().node_id())
    }

    fn sync_grants_from_db(&self) {
        let Some(tdb) = self.node.target_db() else {
            return;
        };
        let mut fresh_policy = TargetPolicy::new();
        if let Ok(state) = tdb.node_state() {
            fresh_policy.set_remote_control_killed(state.killed);
        }
        let active: HashSet<[u8; 32]> = tdb
            .list_paired_controllers(false)
            .map(|list| list.into_iter().map(|c| c.controller_node_id).collect())
            .unwrap_or_default();

        let mut grants_by_ctrl: std::collections::HashMap<[u8; 32], ControllerGrant> =
            std::collections::HashMap::new();
        if let Ok(records) = tdb.list_controller_grants(None) {
            for rec in records {
                if rec.policy == GrantPolicy::Off || !active.contains(&rec.controller_node_id) {
                    continue;
                }
                let Some(cap_id) = CapabilityId::parse(&rec.capability) else {
                    continue;
                };
                let entry = grants_by_ctrl
                    .entry(rec.controller_node_id)
                    .or_insert_with(|| ControllerGrant {
                        max_tier: Tier::Read,
                        allowed_capabilities: HashSet::new(),
                        allow_kill: false,
                    });
                if cap_id == CapabilityId::ControlKill {
                    entry.allow_kill = true;
                } else {
                    let tier = cap_id.def().tier;
                    if tier > entry.max_tier {
                        entry.max_tier = tier;
                    }
                    entry.allowed_capabilities.insert(cap_id);
                }
            }
        }
        for (cid, grant) in grants_by_ctrl {
            fresh_policy.set_grant(cid, grant);
        }
        *self.engine.policy().lock().unwrap() = fresh_policy;
    }

    fn status_code(resp: &TargetResponse) -> u32 {
        match resp {
            TargetResponse::Result(r) => r.status as u32,
            TargetResponse::ConfirmationRequest(_) => 100,
            TargetResponse::Error(e) => 1_000 + e.code as u32,
        }
    }

    fn to_frame(resp: TargetResponse) -> pb::Frame {
        pb::Frame {
            freshness_token: None,
            body: Some(resp.into_frame_body()),
        }
    }
}

impl LocalCommandHandler for ThreatMatrixTargetHandler {
    fn capability_list(&self) -> BoxFuture<'_, Result<pb::CapabilityList, NodeError>> {
        let (list, _) = self.engine.build_manifest();
        Box::pin(async move { Ok(list) })
    }

    fn issue_freshness_token(
        &self,
        ctx: CommandContext,
    ) -> BoxFuture<'_, Result<[u8; 16], NodeError>> {
        let actor = self.actor_id(&ctx);
        let sid = ctx.session_id;
        Box::pin(async move {
            self.engine
                .issue_session_freshness_token(actor, sid)
                .map_err(|e| NodeError::InvalidArgument(e.message))
        })
    }

    fn session_closed(&self, ctx: CommandContext) {
        if let Some(sid) = ctx.session_id {
            let actor = self.actor_id(&ctx);
            self.engine.discard_session_tokens(&actor, sid);
        }
    }

    fn handle_command(
        &self,
        ctx: CommandContext,
        cmd: pb::Command,
    ) -> BoxFuture<'_, Vec<pb::Frame>> {
        self.command_calls.fetch_add(1, Ordering::SeqCst);
        let actor = self.actor_id(&ctx);
        let sid = ctx.session_id;
        let cap = cmd.capability.clone();
        Box::pin(async move {
            self.sync_grants_from_db();
            let resp = self.engine.handle_command_in_session(actor, sid, cmd).await;
            if cap == "control.kill"
                && matches!(
                    &resp,
                    TargetResponse::Result(r) if r.status == pb::Status::Killed as i32
                )
            {
                let _ = self
                    .node
                    .target_db()
                    .unwrap()
                    .set_killed(true, Some(boottime_now_ms()));
            }
            let _ = self.node.audit_db().append(
                actor,
                &cap,
                Self::status_code(&resp),
                *blake3::hash(cap.as_bytes()).as_bytes(),
                boottime_now_ms(),
            );
            vec![Self::to_frame(resp)]
        })
    }

    fn handle_plan(&self, ctx: CommandContext, plan: pb::Plan) -> BoxFuture<'_, Vec<pb::Frame>> {
        let actor = self.actor_id(&ctx);
        let sid = ctx.session_id;
        Box::pin(async move {
            self.sync_grants_from_db();
            let resp = self.engine.handle_plan_in_session(actor, sid, plan).await;
            let _ = self.node.audit_db().append(
                actor,
                "plan",
                Self::status_code(&resp),
                *blake3::hash(b"plan").as_bytes(),
                boottime_now_ms(),
            );
            vec![Self::to_frame(resp)]
        })
    }

    fn handle_cancel(
        &self,
        ctx: CommandContext,
        cancel: pb::Cancel,
    ) -> BoxFuture<'_, Vec<pb::Frame>> {
        let actor = self.actor_id(&ctx);
        Box::pin(async move {
            let cancelled = self.engine.handle_cancel(actor, cancel);
            let _ = self.node.audit_db().append(
                actor,
                "control.cancel",
                pb::Status::Cancelled as u32,
                *blake3::hash(b"control.cancel").as_bytes(),
                boottime_now_ms(),
            );
            vec![pb::Frame {
                freshness_token: None,
                body: Some(pb::frame::Body::Result(pb::Result {
                    request_id: Vec::new(),
                    status: pb::Status::Cancelled as i32,
                    values: vec![pb::Arg {
                        name: "cancelled".into(),
                        value: Some(pb::arg::Value::IntValue(cancelled as i64)),
                    }],
                    files: Vec::new(),
                    items: Vec::new(),
                    pending_request_ids: Vec::new(),
                })),
            }]
        })
    }

    fn handle_confirmation_reply(
        &self,
        ctx: CommandContext,
        reply: pb::ConfirmationReply,
    ) -> BoxFuture<'_, Vec<pb::Frame>> {
        let actor = self.actor_id(&ctx);
        Box::pin(async move {
            self.sync_grants_from_db();
            let resp = self.engine.handle_confirmation_reply(actor, reply).await;
            let _ = self.node.audit_db().append(
                actor,
                "confirmation.reply",
                Self::status_code(&resp),
                *blake3::hash(b"confirmation.reply").as_bytes(),
                boottime_now_ms(),
            );
            vec![Self::to_frame(resp)]
        })
    }

    fn handle_event(
        &self,
        _ctx: CommandContext,
        _event: pb::Event,
    ) -> BoxFuture<'_, Vec<pb::Frame>> {
        Box::pin(async move { Vec::new() })
    }
}

fn record_ctrl_audit(ctrl_node: &OfoNode, cap: &str, frame: &pb::Frame) {
    let status = match &frame.body {
        Some(pb::frame::Body::Result(r)) => r.status as u32,
        Some(pb::frame::Body::ConfirmationRequest(_)) => 100,
        Some(pb::frame::Body::Error(e)) => 1_000 + e.code as u32,
        _ => 0,
    };
    ctrl_node
        .audit_db()
        .append(
            *ctrl_node.identity().node_id(),
            cap,
            status,
            *blake3::hash(cap.as_bytes()).as_bytes(),
            boottime_now_ms(),
        )
        .unwrap();
}

#[tokio::test]
async fn end_to_end_threat_model_ceremony() {
    let ctrl_dir = secure_temp_dir();
    let tgt_dir = secure_temp_dir();
    let imposter_dir = secure_temp_dir();

    let ctrl_node = Arc::new(OfoNode::open(ctrl_dir.path(), NodeMode::Controller).unwrap());
    let tgt_node = Arc::new(OfoNode::open(tgt_dir.path(), NodeMode::Target).unwrap());
    let imposter_node = Arc::new(OfoNode::open(imposter_dir.path(), NodeMode::Target).unwrap());

    let ctrl_id = *ctrl_node.identity().node_id();
    let tgt_id = *tgt_node.identity().node_id();

    let ctrl_clock = Arc::new(ManualClockSource::new(200_000));
    let tgt_clock = Arc::new(ManualClock::new(200_000));

    let allowlists = Arc::new(AllowlistConfig {
        apps: vec![AppEntry {
            id: "firefox".into(),
            label: "Firefox".into(),
            exec: "/usr/bin/true".into(),
            args: Vec::new(),
            process_name: Some("firefox".into()),
        }],
        ..Default::default()
    });
    let adapters = AdapterRegistry::new(
        ProcessExecutor::new(),
        allowlists,
        Arc::new(DefaultPolkitChecker::default()),
    );
    let engine = Arc::new(
        TargetEngine::new(tgt_id, adapters)
            .with_clock(Arc::clone(&tgt_clock) as _)
            .with_policy(TargetPolicy::new()),
    );
    let handler = Arc::new(ThreatMatrixTargetHandler {
        node: Arc::clone(&tgt_node),
        engine,
        command_calls: AtomicUsize::new(0),
    });

    let target_sas_code: Arc<std::sync::Mutex<Option<String>>> =
        Arc::new(std::sync::Mutex::new(None));
    let target_sas_clone = Arc::clone(&target_sas_code);
    let coord = Arc::new(
        PairingCoordinator::new(Arc::clone(&tgt_node)).with_sas_hook(Arc::new(FnSasApproval(
            move |_peer: &str, code: &str| {
                *target_sas_clone.lock().unwrap() = Some(code.to_owned());
                true
            },
        ))),
    );

    let tgt_rt = Arc::new(
        OfoNodeRuntime::builder(Arc::clone(&tgt_node))
            .with_command_handler(Arc::clone(&handler) as _)
            .with_pairing_handler(Arc::clone(&coord) as _)
            .build(),
    );
    let tgt_listener = TargetTcpListener::bind(tgt_rt, IpAddr::V4(Ipv4Addr::LOCALHOST), Some(0))
        .await
        .unwrap()
        .with_pairing_coordinator(Arc::clone(&coord));
    let real_addr = tgt_listener.local_addr();

    let (shut_tx_1, shut_rx_1) = watch::channel(false);
    let tgt_srv_1 = tokio::spawn(tgt_listener.serve(shut_rx_1));

    let (shut_tx, shut_rx) = watch::channel(false);

    // Imposter Target listening on another loopback port (unpaired).
    let imposter_rt = Arc::new(OfoNodeRuntime::new(Arc::clone(&imposter_node)));
    let imposter_listener =
        TargetTcpListener::bind(imposter_rt, IpAddr::V4(Ipv4Addr::LOCALHOST), Some(0))
            .await
            .unwrap();
    let imposter_addr = imposter_listener.local_addr();
    let imposter_srv = tokio::spawn(imposter_listener.serve(shut_rx.clone()));

    // -------------------------------------------------------------------------
    // 1. Short-code Pairing (`Noise_XX` + commit-then-reveal 6-digit SAS) & Default Deny-All
    // -------------------------------------------------------------------------
    coord.arm_window(HandshakePattern::Xx, 90).unwrap();
    let ctrl_sas_code: Arc<std::sync::Mutex<Option<String>>> =
        Arc::new(std::sync::Mutex::new(None));
    let ctrl_sas_clone = Arc::clone(&ctrl_sas_code);

    let pair_outcome = pair_with_short_code(
        &ctrl_node,
        real_addr,
        "workstation-01",
        move |_peer_disp, code| async move {
            *ctrl_sas_clone.lock().unwrap() = Some(code);
            true
        },
    )
    .await
    .unwrap();
    assert_eq!(pair_outcome.peer_node_id, tgt_id);
    assert_eq!(
        ctrl_sas_code.lock().unwrap().as_deref(),
        target_sas_code.lock().unwrap().as_deref()
    );

    let (mut sess0, _) = ControllerSession::open_with(
        &ctrl_node,
        &tgt_id,
        real_addr,
        None,
        ControllerSessionConfig::default(),
        Arc::clone(&ctrl_clock) as _,
    )
    .await
    .unwrap();
    let denied_battery = sess0
        .send_command(make_cmd(1, &tgt_id, "device.battery", Vec::new(), true))
        .await
        .unwrap();
    record_ctrl_audit(&ctrl_node, "device.battery", &denied_battery);
    assert!(
        matches!(
            denied_battery.body,
            Some(pb::frame::Body::Error(e)) if e.code == pb::ErrorCode::Denied as i32
        ),
        "default deny-all must refuse device.battery before grants are added"
    );
    drop(sess0);

    // -------------------------------------------------------------------------
    // 2. Grant Capabilities & Happy-Eyeballs Failover + Negative Caching + Endpoint Update
    // -------------------------------------------------------------------------
    let tdb = tgt_node.target_db().unwrap();
    tdb.set_controller_grant(
        &ctrl_id,
        "device.battery",
        GrantPolicy::Run,
        1_798_156_800_000,
    )
    .unwrap();
    tdb.set_controller_grant(
        &ctrl_id,
        "app.close",
        GrantPolicy::Confirm,
        1_798_156_800_000,
    )
    .unwrap();
    tdb.set_controller_grant(
        &ctrl_id,
        "control.kill",
        GrantPolicy::Run,
        1_798_156_800_000,
    )
    .unwrap();

    // Shut down the original listener so `real_addr` in controller.db becomes a stale closed port.
    let _ = shut_tx_1.send(true);
    tgt_srv_1.await.unwrap().unwrap();

    let cdb = ctrl_node.controller_db().unwrap();
    let warm_cache = WarmDiscoveryCache::new();
    warm_cache.upsert_candidate(DiscoveredEndpoint {
        addr: imposter_addr,
        ephemeral_label: "ofo-imposter99".into(),
        pairing_open: false,
        discovery_tag: None,
    });
    let negative_cache = NegativeEndpointCache::new(Arc::clone(&ctrl_clock) as _, 60_000);

    // With only stale `real_addr` and unpaired `imposter_addr`, connection fails and negatively caches imposter.
    assert!(
        open_session_happy_eyeballs(
            &ctrl_node,
            &tgt_id,
            &warm_cache,
            &negative_cache,
            HappyEyeballsConfig {
                cached_head_start_ms: 20,
                max_concurrent_probes: 4,
                probe_timeout_ms: 300,
                total_budget_ms: 500,
            },
            None,
            ControllerSessionConfig::default(),
            Arc::clone(&ctrl_clock) as _,
        )
        .await
        .is_err()
    );
    assert!(
        negative_cache.is_blocked(
            &tgt_id,
            imposter_addr.ip(),
            imposter_addr.port(),
            "ofo-imposter99"
        ),
        "unpaired imposter mDNS candidate must be negatively cached"
    );

    // Restart Target on a new port (`real_addr_2`, not yet in controller.db) and advertise via warm_cache.
    let tgt_rt_2 = Arc::new(
        OfoNodeRuntime::builder(Arc::clone(&tgt_node))
            .with_command_handler(Arc::clone(&handler) as _)
            .with_pairing_handler(Arc::clone(&coord) as _)
            .build(),
    );
    let tgt_listener_2 =
        TargetTcpListener::bind(tgt_rt_2, IpAddr::V4(Ipv4Addr::LOCALHOST), Some(0))
            .await
            .unwrap()
            .with_pairing_coordinator(Arc::clone(&coord));
    let real_addr_2 = tgt_listener_2.local_addr();
    let tgt_srv = tokio::spawn(tgt_listener_2.serve(shut_rx.clone()));

    warm_cache.upsert_candidate(DiscoveredEndpoint {
        addr: real_addr_2,
        ephemeral_label: "ofo-real02".into(),
        pairing_open: false,
        discovery_tag: None,
    });

    let (mut sess1, _) = open_session_happy_eyeballs(
        &ctrl_node,
        &tgt_id,
        &warm_cache,
        &negative_cache,
        HappyEyeballsConfig {
            cached_head_start_ms: 50,
            max_concurrent_probes: 8,
            probe_timeout_ms: 500,
            total_budget_ms: 1_500,
        },
        None,
        ControllerSessionConfig::default(),
        Arc::clone(&ctrl_clock) as _,
    )
    .await
    .unwrap();
    assert_eq!(sess1.ik_session().remote_addr(), real_addr_2);

    let endpoints = cdb.list_endpoints(&tgt_id).unwrap();
    assert!(
        endpoints
            .iter()
            .any(|ep| ep.addr == real_addr_2.to_string()),
        "controller.db peer_endpoints must record newly authenticated real_addr_2"
    );

    // -------------------------------------------------------------------------
    // 3. Tier 0 `device.battery` (`dry_run: true`) & Spoofed `target_node` Rejection
    // -------------------------------------------------------------------------
    let ok_battery = sess1
        .send_command(make_cmd(2, &tgt_id, "device.battery", Vec::new(), true))
        .await
        .unwrap();
    record_ctrl_audit(&ctrl_node, "device.battery", &ok_battery);
    assert!(matches!(
        ok_battery.body,
        Some(pb::frame::Body::Result(r)) if r.status == pb::Status::Ok as i32
    ));

    let spoofed_target_id = *imposter_node.identity().node_id();
    let spoofed_resp = sess1
        .send_command(make_cmd(
            3,
            &spoofed_target_id,
            "device.battery",
            Vec::new(),
            true,
        ))
        .await
        .unwrap();
    assert!(
        matches!(
            spoofed_resp.body,
            Some(pb::frame::Body::Error(e)) if e.code == pb::ErrorCode::Denied as i32
        ),
        "spoofed target_node must be rejected by Target listener"
    );

    // -------------------------------------------------------------------------
    // 4. Tier 2 `app.close` (`dry_run: true`) -> TCP Disconnect -> 1-RTT Reconnect Confirm
    // -------------------------------------------------------------------------
    let challenge_frame = sess1
        .send_command(make_cmd(
            4,
            &tgt_id,
            "app.close",
            close_firefox_args(),
            true,
        ))
        .await
        .unwrap();
    record_ctrl_audit(&ctrl_node, "app.close", &challenge_frame);
    let challenge_id = match challenge_frame.body {
        Some(pb::frame::Body::ConfirmationRequest(req)) => req.challenge_id,
        other => panic!("expected ConfirmationRequest, got {other:?}"),
    };

    drop(sess1);
    ctrl_clock.advance(10_000);
    tgt_clock.advance(10_000);

    let (mut sess2, _) = open_session_happy_eyeballs(
        &ctrl_node,
        &tgt_id,
        &warm_cache,
        &negative_cache,
        HappyEyeballsConfig::default(),
        None,
        ControllerSessionConfig::default(),
        Arc::clone(&ctrl_clock) as _,
    )
    .await
    .unwrap();
    let confirmed = sess2
        .send_confirmation_reply(pb::ConfirmationReply {
            challenge_id,
            approved: true,
            otp: None,
        })
        .await
        .unwrap();
    record_ctrl_audit(&ctrl_node, "confirmation.reply", &confirmed);
    assert!(matches!(
        confirmed.body,
        Some(pb::frame::Body::Result(r)) if r.status == pb::Status::Ok as i32
    ));

    // -------------------------------------------------------------------------
    // 5. Simulated > 60 s System Suspend (`61_000 ms`) Rejection + Cancel & Kill Immunity
    // -------------------------------------------------------------------------
    let pre_sleep_token = sess2.current_freshness_token().unwrap();
    let challenge_frame_b = sess2
        .send_command(make_cmd(
            5,
            &tgt_id,
            "app.close",
            close_firefox_args(),
            true,
        ))
        .await
        .unwrap();
    let challenge_id_b = match challenge_frame_b.body {
        Some(pb::frame::Body::ConfirmationRequest(req)) => req.challenge_id,
        other => panic!("expected ConfirmationRequest, got {other:?}"),
    };

    let calls_before_sleep = handler.command_calls.load(Ordering::SeqCst);
    ctrl_clock.advance(61_000);
    tgt_clock.advance(61_000);

    let mut buffered_cmd = make_cmd(6, &tgt_id, "device.battery", Vec::new(), true);
    buffered_cmd.meta.as_mut().unwrap().freshness_token = pre_sleep_token.to_vec();
    let stale_resp = sess2
        .send_raw_command_without_refresh(buffered_cmd)
        .await
        .unwrap();
    record_ctrl_audit(&ctrl_node, "device.battery", &stale_resp);
    assert!(matches!(
        stale_resp.body,
        Some(pb::frame::Body::Error(e)) if e.code == pb::ErrorCode::StaleToken as i32
    ));
    // Confirm strictly 1 call (zero automatic retry on StaleToken).
    assert_eq!(
        handler.command_calls.load(Ordering::SeqCst),
        calls_before_sleep + 1
    );

    let expired_resp = sess2
        .send_confirmation_reply(pb::ConfirmationReply {
            challenge_id: challenge_id_b,
            approved: true,
            otp: None,
        })
        .await
        .unwrap();
    assert!(matches!(
        expired_resp.body,
        Some(pb::frame::Body::Error(e)) if e.code == pb::ErrorCode::ChallengeExpired as i32
    ));

    let cancel_resp = sess2
        .send_cancel(pb::Cancel {
            what: Some(pb::cancel::What::RequestId(vec![5; 16])),
        })
        .await
        .unwrap();
    record_ctrl_audit(&ctrl_node, "control.cancel", &cancel_resp);
    assert!(matches!(
        cancel_resp.body,
        Some(pb::frame::Body::Result(r)) if r.status == pb::Status::Cancelled as i32
    ));

    let kill_resp = sess2
        .send_command(make_cmd(7, &tgt_id, "control.kill", Vec::new(), false))
        .await
        .unwrap();
    record_ctrl_audit(&ctrl_node, "control.kill", &kill_resp);
    assert!(matches!(
        kill_resp.body,
        Some(pb::frame::Body::Result(r)) if r.status == pb::Status::Killed as i32
    ));
    assert!(tdb.node_state().unwrap().killed);
    drop(sess2);

    // -------------------------------------------------------------------------
    // 6. Controller Revocation -> Silent Drop (0 Bytes Written) & Audit Chain Verification
    // -------------------------------------------------------------------------
    assert!(
        tdb.revoke_controller_by_display_id(ctrl_node.identity().display_id())
            .expect("revoking paired controller must succeed")
    );

    // Session open via Happy-Eyeballs must fail.
    assert!(
        open_session_happy_eyeballs(
            &ctrl_node,
            &tgt_id,
            &warm_cache,
            &negative_cache,
            HappyEyeballsConfig {
                cached_head_start_ms: 50,
                max_concurrent_probes: 4,
                probe_timeout_ms: 300,
                total_budget_ms: 500,
            },
            None,
            ControllerSessionConfig::default(),
            Arc::clone(&ctrl_clock) as _,
        )
        .await
        .is_err()
    );

    // Explicitly verify 0 bytes are written on the wire when a revoked Controller sends Noise_IK Msg 1.
    let preamble = Preamble::new(HandshakePattern::Ik);
    let peer = cdb.get_peer(&tgt_id).unwrap().unwrap();
    let mut hs = snow::Builder::new(HandshakePattern::Ik.noise_params())
        .prologue(&preamble.to_bytes())
        .unwrap()
        .local_private_key(ctrl_node.identity().private_key())
        .unwrap()
        .remote_public_key(&peer.static_pubkey)
        .unwrap()
        .build_initiator()
        .unwrap();
    let counter = cdb
        .next_ik_sent_counter(&tgt_id, ctrl_clock.now_ms())
        .unwrap();
    let mut msg1_buf = [0u8; 128];
    let msg1_len = hs
        .write_message(&counter.to_be_bytes(), &mut msg1_buf)
        .unwrap();

    let mut raw_stream = TcpStream::connect(real_addr_2).await.unwrap();
    raw_stream.write_all(&preamble.to_bytes()).await.unwrap();
    let mut framed_raw = Framed::new(raw_stream, wire_length_codec());
    framed_raw
        .send(Bytes::copy_from_slice(&msg1_buf[..msg1_len]))
        .await
        .unwrap();
    let mut raw_inner = framed_raw.into_inner();
    let mut reply_buf = [0u8; 64];
    let n = tokio::time::timeout(Duration::from_millis(500), raw_inner.read(&mut reply_buf))
        .await
        .expect("Target must close socket promptly without stalling")
        .unwrap();
    assert_eq!(
        n, 0,
        "revoked controller Noise_IK handshake must return 0 bytes"
    );

    // Audit hash-chain integrity MUST pass on both Controller and Target Nodes.
    let ctrl_audit = ctrl_node.audit_db().verify_integrity().unwrap();
    assert!(ctrl_audit.entry_count >= 5);
    let tgt_audit = tgt_node.audit_db().verify_integrity().unwrap();
    assert!(tgt_audit.entry_count >= 5);

    let _ = shut_tx.send(true);
    tgt_srv.await.unwrap().unwrap();
    imposter_srv.await.unwrap().unwrap();
}
