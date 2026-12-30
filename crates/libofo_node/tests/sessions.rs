use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use libofo_node::{
    BoxFuture, CommandContext, ControllerSession, ControllerSessionConfig, LocalCommandHandler,
    ManualClockSource, NodeError, NodeMode, OfoNode, OfoNodeRuntime, PairedControllerRecord,
    PeerRecord, TargetTcpListener, dispatch_kill_resilient,
};
use ofo_catalog::{CapabilityId, Tier};
use ofo_proto::{PROTOCOL_VERSION, pb};
use ofo_target::{
    AdapterRegistry, AllowlistConfig, AppEntry, ControllerGrant, DefaultPolkitChecker, ManualClock,
    ProcessExecutor, TargetEngine, TargetPolicy, TargetResponse,
};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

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
            name: "workstation-01".into(),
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

struct TestTargetHandler {
    node: Arc<OfoNode>,
    engine: Arc<TargetEngine>,
    command_calls: AtomicUsize,
}

impl TestTargetHandler {
    fn actor_id(&self, ctx: &CommandContext) -> [u8; 32] {
        ctx.authenticated_source_node
            .unwrap_or(*self.node.identity().node_id())
    }

    fn to_frame(resp: TargetResponse) -> pb::Frame {
        pb::Frame {
            freshness_token: None,
            body: Some(resp.into_frame_body()),
        }
    }
}

impl LocalCommandHandler for TestTargetHandler {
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
        Box::pin(async move {
            let resp = self.engine.handle_command_in_session(actor, sid, cmd).await;
            vec![Self::to_frame(resp)]
        })
    }

    fn handle_plan(&self, ctx: CommandContext, plan: pb::Plan) -> BoxFuture<'_, Vec<pb::Frame>> {
        let actor = self.actor_id(&ctx);
        let sid = ctx.session_id;
        Box::pin(async move {
            let resp = self.engine.handle_plan_in_session(actor, sid, plan).await;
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
            let resp = self.engine.handle_confirmation_reply(actor, reply).await;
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

struct SessionTestHarness {
    _ctrl_dir: TempDir,
    _tgt_dir: TempDir,
    ctrl_node: OfoNode,
    tgt_node: Arc<OfoNode>,
    ctrl_clock: Arc<ManualClockSource>,
    tgt_clock: Arc<ManualClock>,
    handler: Arc<TestTargetHandler>,
}

fn build_test_harness() -> SessionTestHarness {
    let ctrl_dir = secure_temp_dir();
    let tgt_dir = secure_temp_dir();
    let ctrl_node = OfoNode::open(ctrl_dir.path(), NodeMode::Controller).unwrap();
    let tgt_node = Arc::new(OfoNode::open(tgt_dir.path(), NodeMode::Target).unwrap());
    pair_nodes(&ctrl_node, &tgt_node);

    let ctrl_clock = Arc::new(ManualClockSource::new(100_000));
    let tgt_clock = Arc::new(ManualClock::new(100_000));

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

    let mut policy = TargetPolicy::new();
    policy.set_grant(
        *ctrl_node.identity().node_id(),
        ControllerGrant {
            max_tier: Tier::Disruptive,
            allowed_capabilities: [CapabilityId::DeviceBattery, CapabilityId::AppClose]
                .into_iter()
                .collect(),
            allow_kill: true,
        },
    );

    let engine = Arc::new(
        TargetEngine::new(*tgt_node.identity().node_id(), adapters)
            .with_clock(Arc::clone(&tgt_clock) as _)
            .with_policy(policy),
    );
    let handler = Arc::new(TestTargetHandler {
        node: Arc::clone(&tgt_node),
        engine,
        command_calls: AtomicUsize::new(0),
    });

    SessionTestHarness {
        _ctrl_dir: ctrl_dir,
        _tgt_dir: tgt_dir,
        ctrl_node,
        tgt_node,
        ctrl_clock,
        tgt_clock,
        handler,
    }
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

#[tokio::test]
async fn hello_syncs_manifest_only_on_hash_change_and_discards_token_on_session_close() {
    let h = build_test_harness();
    let tgt_id = *h.tgt_node.identity().node_id();

    let rt = Arc::new(
        OfoNodeRuntime::builder(Arc::clone(&h.tgt_node))
            .with_command_handler(h.handler)
            .build(),
    );
    let listener = TargetTcpListener::bind(rt, IpAddr::V4(Ipv4Addr::LOCALHOST), Some(0))
        .await
        .unwrap();
    let addr = listener.local_addr();
    let (tx, rx) = watch::channel(false);
    let srv_task = tokio::spawn(listener.serve(rx));

    // 1. First session (`cached_manifest_hash = None`) fetches `CapabilityList`.
    let (sess1, fetched1) = ControllerSession::open_with(
        &h.ctrl_node,
        &tgt_id,
        addr,
        None,
        ControllerSessionConfig::default(),
        Arc::clone(&h.ctrl_clock) as _,
    )
    .await
    .unwrap();
    let list1 = fetched1.expect("first open without cached hash must fetch CapabilityList");
    assert!(!list1.capabilities.is_empty());
    let manifest_hash = sess1
        .manifest_hash()
        .expect("Target Hello must advertise manifest_hash");
    let sess1_token = sess1
        .current_freshness_token()
        .expect("Target Hello must issue initial freshness_token");

    // Close session 1 and allow the Target task to process EOF and discard session-bound tokens.
    drop(sess1);
    tokio::time::sleep(Duration::from_millis(25)).await;

    // 2. Second session (`cached_manifest_hash = Some(manifest_hash)`) does NOT fetch CapabilityList.
    let (mut sess2, fetched2) = ControllerSession::open_with(
        &h.ctrl_node,
        &tgt_id,
        addr,
        Some(manifest_hash),
        ControllerSessionConfig::default(),
        Arc::clone(&h.ctrl_clock) as _,
    )
    .await
    .unwrap();
    assert!(
        fetched2.is_none(),
        "matching manifest_hash must skip CapabilityListRequest"
    );

    // 3. Replaying session 1's `freshness_token` on session 2 must be rejected (`ERROR_CODE_STALE_TOKEN`).
    let mut old_tok_cmd = make_cmd(10, &tgt_id, "device.battery", Vec::new(), true);
    old_tok_cmd.meta.as_mut().unwrap().freshness_token = sess1_token.to_vec();
    let stale_reply = sess2
        .send_raw_command_without_refresh(old_tok_cmd)
        .await
        .unwrap();
    assert!(matches!(
        stale_reply.body,
        Some(pb::frame::Body::Error(e)) if e.code == pb::ErrorCode::StaleToken as i32
    ));

    // 4. Normal `send_command` on session 2 uses session 2's own token and succeeds.
    let ok_reply = sess2
        .send_command(make_cmd(11, &tgt_id, "device.battery", Vec::new(), true))
        .await
        .unwrap();
    assert!(matches!(
        ok_reply.body,
        Some(pb::frame::Body::Result(r)) if r.status == pb::Status::Ok as i32
    ));

    let _ = tx.send(true);
    srv_task.await.unwrap().unwrap();
}

#[tokio::test]
async fn proactive_refresh_past_20s_and_stale_token_never_auto_retried() {
    let h = build_test_harness();
    let tgt_id = *h.tgt_node.identity().node_id();

    let rt = Arc::new(
        OfoNodeRuntime::builder(Arc::clone(&h.tgt_node))
            .with_command_handler(Arc::clone(&h.handler) as _)
            .build(),
    );
    let listener = TargetTcpListener::bind(rt, IpAddr::V4(Ipv4Addr::LOCALHOST), Some(0))
        .await
        .unwrap();
    let addr = listener.local_addr();
    let (tx, rx) = watch::channel(false);
    let srv_task = tokio::spawn(listener.serve(rx));

    let (mut sess, _) = ControllerSession::open_with(
        &h.ctrl_node,
        &tgt_id,
        addr,
        None,
        ControllerSessionConfig::default(),
        Arc::clone(&h.ctrl_clock) as _,
    )
    .await
    .unwrap();
    assert_eq!(sess.refresh_count(), 0);

    // 1. Advance both sleep-counting clocks by 21 s (> 20 s proactive refresh threshold, < 30 s TTL).
    h.ctrl_clock.advance(21_000);
    h.tgt_clock.advance(21_000);

    let ok_reply = sess
        .send_command(make_cmd(20, &tgt_id, "device.battery", Vec::new(), true))
        .await
        .unwrap();
    assert!(matches!(
        ok_reply.body,
        Some(pb::frame::Body::Result(r)) if r.status == pb::Status::Ok as i32
    ));
    assert_eq!(
        sess.refresh_count(),
        1,
        "Controller must proactively send TokenRefresh past 20 s"
    );
    assert_eq!(h.handler.command_calls.load(Ordering::SeqCst), 1);

    // 2. Simulate an in-flight / suspend delay where Target's sleep-counting clock advances 31 s
    //    past token issuance while Controller already dispatched before seeing the clock jump.
    h.tgt_clock.advance(31_000);
    let stale_reply = sess
        .send_command(make_cmd(21, &tgt_id, "device.battery", Vec::new(), true))
        .await
        .unwrap();
    assert!(matches!(
        stale_reply.body,
        Some(pb::frame::Body::Error(e)) if e.code == pb::ErrorCode::StaleToken as i32
    ));
    // Stale token MUST NEVER be automatically retried (`command_calls` increased by strictly 1, not 2).
    assert_eq!(h.handler.command_calls.load(Ordering::SeqCst), 2);

    let _ = tx.send(true);
    srv_task.await.unwrap().unwrap();
}

#[tokio::test]
async fn mid_approval_reconnect_and_over_60s_sleep_wake_rejection() {
    let h = build_test_harness();
    let tgt_id = *h.tgt_node.identity().node_id();

    let rt = Arc::new(
        OfoNodeRuntime::builder(Arc::clone(&h.tgt_node))
            .with_command_handler(h.handler)
            .build(),
    );
    let listener = TargetTcpListener::bind(rt, IpAddr::V4(Ipv4Addr::LOCALHOST), Some(0))
        .await
        .unwrap();
    let addr = listener.local_addr();
    let (tx, rx) = watch::channel(false);
    let srv_task = tokio::spawn(listener.serve(rx));

    let close_firefox_args = || {
        vec![pb::Arg {
            name: "app_id".into(),
            value: Some(pb::arg::Value::StringValue("firefox".into())),
        }]
    };

    // Part A: Mid-approval 1-RTT Noise_IK reconnect within 60 s succeeds with NO freshness_token.
    let (mut sess_a, _) = ControllerSession::open_with(
        &h.ctrl_node,
        &tgt_id,
        addr,
        None,
        ControllerSessionConfig::default(),
        Arc::clone(&h.ctrl_clock) as _,
    )
    .await
    .unwrap();

    let challenge_frame_a = sess_a
        .send_command(make_cmd(
            30,
            &tgt_id,
            "app.close",
            close_firefox_args(),
            true,
        ))
        .await
        .unwrap();
    let challenge_id_a = match challenge_frame_a.body {
        Some(pb::frame::Body::ConfirmationRequest(req)) => req.challenge_id,
        other => panic!("expected ConfirmationRequest, got {other:?}"),
    };

    // Drop the TCP socket (simulating switching to an authenticator app / mobile OS backgrounding).
    drop(sess_a);
    h.ctrl_clock.advance(12_000);
    h.tgt_clock.advance(12_000);

    let (mut reconnected_a, _) = ControllerSession::open_with(
        &h.ctrl_node,
        &tgt_id,
        addr,
        None,
        ControllerSessionConfig::default(),
        Arc::clone(&h.ctrl_clock) as _,
    )
    .await
    .unwrap();

    let approved_a = reconnected_a
        .send_confirmation_reply(pb::ConfirmationReply {
            challenge_id: challenge_id_a,
            approved: true,
            otp: None,
        })
        .await
        .unwrap();
    assert!(matches!(
        approved_a.body,
        Some(pb::frame::Body::Result(r)) if r.status == pb::Status::Ok as i32
    ));

    // Part B: > 60 s sleep/wake test (`CLOCK_BOOTTIME` advances 61,000 ms across system suspend).
    let pre_sleep_token = reconnected_a.current_freshness_token().unwrap();
    let challenge_frame_b = reconnected_a
        .send_command(make_cmd(
            31,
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

    // Simulate 61 s system suspend across both sleep-counting clocks without closing the socket.
    h.ctrl_clock.advance(61_000);
    h.tgt_clock.advance(61_000);

    // 1. A buffered pre-sleep command carrying `pre_sleep_token` MUST be rejected (`StaleToken`).
    let mut buffered_cmd = make_cmd(32, &tgt_id, "device.battery", Vec::new(), true);
    buffered_cmd.meta.as_mut().unwrap().freshness_token = pre_sleep_token.to_vec();
    let buffered_resp = reconnected_a
        .send_raw_command_without_refresh(buffered_cmd)
        .await
        .unwrap();
    assert!(matches!(
        buffered_resp.body,
        Some(pb::frame::Body::Error(e)) if e.code == pb::ErrorCode::StaleToken as i32
    ));

    // 2. The pre-sleep confirmation challenge (`> 60 s` old) MUST be rejected (`ChallengeExpired`).
    let expired_resp = reconnected_a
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

    // 3. `Cancel` and `control.kill` bypass `freshness_token` age checks and remain honored immediately!
    let cancel_resp = reconnected_a
        .send_cancel(pb::Cancel {
            what: Some(pb::cancel::What::RequestId(vec![31; 16])),
        })
        .await
        .unwrap();
    assert!(matches!(
        cancel_resp.body,
        Some(pb::frame::Body::Result(r)) if r.status == pb::Status::Cancelled as i32
    ));

    let kill_resp = reconnected_a
        .send_command(make_cmd(33, &tgt_id, "control.kill", Vec::new(), false))
        .await
        .unwrap();
    assert!(matches!(
        kill_resp.body,
        Some(pb::frame::Body::Result(r)) if r.status == pb::Status::Killed as i32
    ));

    let _ = tx.send(true);
    srv_task.await.unwrap().unwrap();
}

/// TCP forwarder that forwards normally while `blackhole == false`, and silently swallows
/// Controller -> Target bytes without closing TCP once `blackhole == true` (simulating a half-open Wi-Fi socket).
async fn spawn_blackhole_proxy(
    target_addr: SocketAddr,
    blackhole: Arc<AtomicBool>,
) -> (SocketAddr, watch::Sender<bool>) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let proxy_addr = listener.local_addr().unwrap();
    let (stop_tx, mut stop_rx) = watch::channel(false);

    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = stop_rx.changed() => break,
                Ok((mut downstream, _)) = listener.accept() => {
                    let bh = Arc::clone(&blackhole);
                    tokio::spawn(async move {
                        let Ok(mut upstream) = TcpStream::connect(target_addr).await else {
                            return;
                        };
                        let (mut dr, mut dw) = downstream.split();
                        let (mut ur, mut uw) = upstream.split();

                        let d2u = async {
                            let mut buf = [0u8; 4096];
                            while let Ok(n) = dr.read(&mut buf).await {
                                if n == 0 { break; }
                                if bh.load(Ordering::SeqCst) {
                                    // Swallow packets without closing TCP (half-open blackhole).
                                    continue;
                                }
                                if uw.write_all(&buf[..n]).await.is_err() { break; }
                            }
                        };
                        let u2d = async {
                            let mut buf = [0u8; 4096];
                            while let Ok(n) = ur.read(&mut buf).await {
                                if n == 0 { break; }
                                if bh.load(Ordering::SeqCst) {
                                    continue;
                                }
                                if dw.write_all(&buf[..n]).await.is_err() { break; }
                            }
                        };
                        tokio::select! {
                            _ = d2u => {}
                            _ = u2d => {}
                        }
                    });
                }
            }
        }
    });

    (proxy_addr, stop_tx)
}

#[tokio::test]
async fn resilient_kill_opens_parallel_session_on_half_open_socket_and_idle_timer_closes_session() {
    let h = build_test_harness();
    let tgt_id = *h.tgt_node.identity().node_id();

    let rt = Arc::new(
        OfoNodeRuntime::builder(Arc::clone(&h.tgt_node))
            .with_command_handler(h.handler)
            .build(),
    );
    let listener = TargetTcpListener::bind(rt, IpAddr::V4(Ipv4Addr::LOCALHOST), Some(0))
        .await
        .unwrap()
        .with_idle_timeout_ms(120);
    let real_addr = listener.local_addr();
    let (tx, rx) = watch::channel(false);
    let srv_task = tokio::spawn(listener.serve(rx));

    // 1. Verify Target idle timeout closes an inactive session, and `TokenRefresh` alone does NOT reset it.
    {
        let (mut idle_sess, _) = ControllerSession::open_with(
            &h.ctrl_node,
            &tgt_id,
            real_addr,
            None,
            ControllerSessionConfig::default(),
            Arc::clone(&h.ctrl_clock) as _,
        )
        .await
        .unwrap();

        tokio::time::sleep(Duration::from_millis(70)).await;
        // Send TokenRefresh at t = 70 ms (must NOT reset the 120 ms idle deadline!).
        idle_sess.refresh_token().await.unwrap();
        tokio::time::sleep(Duration::from_millis(80)).await;

        // By t = 150 ms (> 120 ms), Target must have closed the idle session cleanly.
        let closed = idle_sess.ik_session_mut().next_frame().await.unwrap();
        assert!(
            closed.is_none(),
            "idle session should have closed even after TokenRefresh"
        );
    }

    // 2. Half-open Wi-Fi blackhole test for Tier 9 `dispatch_kill_resilient`.
    let blackhole = Arc::new(AtomicBool::new(false));
    let (proxy_addr, stop_proxy) = spawn_blackhole_proxy(real_addr, Arc::clone(&blackhole)).await;

    let (mut primary_sess, _) = ControllerSession::open_with(
        &h.ctrl_node,
        &tgt_id,
        proxy_addr,
        None,
        ControllerSessionConfig::default(),
        Arc::clone(&h.ctrl_clock) as _,
    )
    .await
    .unwrap();

    // Flip the proxy into half-open blackhole mode, then dispatch `control.kill` with a 60 ms ACK deadline.
    blackhole.store(true, Ordering::SeqCst);
    let kill_cmd = make_cmd(40, &tgt_id, "control.kill", Vec::new(), false);
    let kill_resp = dispatch_kill_resilient(
        &mut primary_sess,
        &h.ctrl_node,
        &tgt_id,
        real_addr,
        kill_cmd,
        Duration::from_millis(60),
    )
    .await
    .unwrap();

    assert!(matches!(
        kill_resp.body,
        Some(pb::frame::Body::Result(r)) if r.status == pb::Status::Killed as i32
    ));

    let _ = stop_proxy.send(true);
    let _ = tx.send(true);
    srv_task.await.unwrap().unwrap();
}
