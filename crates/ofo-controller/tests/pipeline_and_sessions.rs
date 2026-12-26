use ofo_catalog::CapabilityId;
use ofo_controller::{
    ClarificationReason, IntentPipeline, LintSeverity, LintWarningKind, PeerDirectory, PeerInfo,
    PipelineInput, PipelineOutcome, PriorityStage, SessionManager, TriggerKind, UiSurfaceId,
    UserAlias, lint_trigger_phrase,
};
use ofo_proto::pb;

fn make_directory() -> PeerDirectory {
    let mut dir = PeerDirectory::new([0x01; 32], "local-host", false);
    dir.upsert_peer(
        PeerInfo::new([0x02; 32], "office-laptop")
            .with_aliases(["office", "work laptop"])
            .with_groups(["work"]),
    );
    dir.upsert_peer(
        PeerInfo::new([0x03; 32], "media-box")
            .with_aliases(["tv"])
            .with_groups(["living"]),
    );
    dir
}

#[test]
fn safety_commands_cannot_be_shadowed_by_user_aliases() {
    let dir = make_directory();
    let mut sessions = SessionManager::new();
    let pipeline = IntentPipeline::with_aliases(vec![
        UserAlias::new("cancel", CapabilityId::AudioMute),
        UserAlias::new("halt", CapabilityId::DeviceBattery),
        UserAlias::new("kill", CapabilityId::DeviceStatus),
    ]);

    let cancel_out = pipeline.evaluate(
        &UiSurfaceId::Cli,
        &mut sessions,
        &dir,
        &PipelineInput::from_text("cancel"),
    );
    assert_eq!(
        cancel_out.trace.priority_stage,
        PriorityStage::SafetyAndPendingReply
    );
    assert!(matches!(cancel_out.outcome, PipelineOutcome::Cancel { .. }));

    let kill_out = pipeline.evaluate(
        &UiSurfaceId::Cli,
        &mut sessions,
        &dir,
        &PipelineInput::from_text("kill"),
    );
    assert_eq!(
        kill_out.trace.priority_stage,
        PriorityStage::SafetyAndPendingReply
    );
    assert!(matches!(
        kill_out.outcome,
        PipelineOutcome::Ready(cmd)
            if cmd.capability == CapabilityId::ControlKill && cmd.bypasses_freshness_token
    ));
}

#[test]
fn pending_tier2_confirmation_is_isolated_per_ui_surface() {
    let dir = make_directory();
    let mut sessions = SessionManager::new();
    let pipeline = IntentPipeline::new();

    // Trigger Tier 2 confirmation on CLI.
    let first = pipeline.evaluate(
        &UiSurfaceId::Cli,
        &mut sessions,
        &dir,
        &PipelineInput::from_text("shut down office-laptop"),
    );
    let challenge_id = match first.outcome {
        PipelineOutcome::NeedsConfirmation {
            challenge_id,
            capability,
            ..
        } => {
            assert_eq!(capability, CapabilityId::PowerShutdown);
            challenge_id
        }
        other => panic!("expected NeedsConfirmation, got {other:?}"),
    };

    // Saying "yes" on the HUD must NOT confirm the CLI's pending shutdown.
    let hud_reply = pipeline.evaluate(
        &UiSurfaceId::Hud,
        &mut sessions,
        &dir,
        &PipelineInput::from_text("yes"),
    );
    assert!(!matches!(
        hud_reply.outcome,
        PipelineOutcome::ConfirmationDecision { .. }
    ));

    // Voice confirmation disallowed must refuse pending Tier 2 voice reply.
    let voice_refused = pipeline.evaluate(
        &UiSurfaceId::Cli,
        &mut sessions,
        &dir,
        &PipelineInput::from_hypotheses(vec!["yes".into()]).with_voice_confirm_allowed(false),
    );
    assert!(matches!(
        voice_refused.outcome,
        PipelineOutcome::Refused { .. }
    ));

    // Confirming via text on CLI resolves the exact challenge_id.
    let cli_confirm = pipeline.evaluate(
        &UiSurfaceId::Cli,
        &mut sessions,
        &dir,
        &PipelineInput::from_text("yes"),
    );
    assert!(matches!(
        cli_confirm.outcome,
        PipelineOutcome::ConfirmationDecision {
            challenge_id: cid,
            approved: true,
            capability: CapabilityId::PowerShutdown,
            ..
        } if cid == challenge_id
    ));
}

#[test]
fn missing_slot_triggers_clarification_and_resolves_in_session() {
    let dir = make_directory();
    let mut sessions = SessionManager::new();
    let pipeline = IntentPipeline::new();

    let out1 = pipeline.evaluate(
        &UiSurfaceId::Cli,
        &mut sessions,
        &dir,
        &PipelineInput::from_text("set volume to"),
    );
    assert!(matches!(
        out1.outcome,
        PipelineOutcome::NeedsClarification {
            reason: ClarificationReason::MissingSlot {
                capability: CapabilityId::AudioVolumeSet,
                slot: "percent",
            },
            ..
        }
    ));

    // Replying with the missing slot value completes the command.
    let out2 = pipeline.evaluate(
        &UiSurfaceId::Cli,
        &mut sessions,
        &dir,
        &PipelineInput::from_text("45"),
    );
    assert_eq!(
        out2.trace.priority_stage,
        PriorityStage::ActiveSessionClarification
    );
    assert!(matches!(
        out2.outcome,
        PipelineOutcome::Ready(cmd) if cmd.capability == CapabilityId::AudioVolumeSet
    ));
}

#[test]
fn trace_report_format_explain_includes_stage_target_capability_and_policy() {
    let dir = make_directory();
    let mut sessions = SessionManager::new();
    let pipeline = IntentPipeline::new();

    let out = pipeline.evaluate(
        &UiSurfaceId::Cli,
        &mut sessions,
        &dir,
        &PipelineInput::from_text("check battery on office-laptop"),
    );
    let explain = out.trace.format_explain();
    assert!(explain.contains("stage:"));
    assert!(explain.contains("office-laptop"));
    assert!(explain.contains("device.battery"));
    assert!(explain.contains("policy_preview: tier=0"));
}

#[test]
fn controller_only_local_node_rejects_omitted_target() {
    let dir = PeerDirectory::new([0x01; 32], "phone", true);
    let mut sessions = SessionManager::new();
    let pipeline = IntentPipeline::new();

    let out = pipeline.evaluate(
        &UiSurfaceId::Cli,
        &mut sessions,
        &dir,
        &PipelineInput::from_text("mute audio").with_origin(pb::Origin::Text),
    );
    assert!(
        matches!(
            out.outcome,
            PipelineOutcome::TargetError(_) | PipelineOutcome::Refused { .. }
        ),
        "unexpected outcome: {:?}",
        out.outcome
    );
}

#[test]
fn phonetic_linter_flags_safety_keywords_short_triggers_and_peer_collisions() {
    let dir = make_directory();

    let safety = lint_trigger_phrase("cancel", TriggerKind::Alias, &dir, &[]);
    assert!(safety.has_blocking_errors());
    assert!(
        safety
            .warnings
            .iter()
            .any(|w| w.kind == LintWarningKind::ShadowedSafetyKeyword
                && w.severity == LintSeverity::Error)
    );

    let short = lint_trigger_phrase("mute", TriggerKind::Alias, &dir, &[]);
    assert!(
        short
            .warnings
            .iter()
            .any(|w| w.kind == LintWarningKind::SingleSyllable)
    );

    let peer_collision = lint_trigger_phrase("office laptop", TriggerKind::Alias, &dir, &[]);
    assert!(
        peer_collision
            .warnings
            .iter()
            .any(|w| w.kind == LintWarningKind::PeerCollision)
    );
}
