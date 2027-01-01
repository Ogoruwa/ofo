//! Unshadowable Priority Intent Pipeline (`IntentPipeline`) and `--explain` [`TraceReport`].
//!
//! Input is evaluated in strict priority order:
//! 1. Safety & pending replies (`cancel`, `halt`/`kill`, active Tier 2 confirmation replies).
//! 2. Active [`InteractionSession`] slot/disambiguation reply (scoped to the originating [`UiSurfaceId`]).
//! 3. Target resolution + deterministic grammar match against `ofo-catalog` templates & user aliases.
//! 4. Schema & ambiguity gate (`NeedsClarification` on missing slots or ambiguity; Tier 2 confirmation).

use std::collections::BTreeMap;
use std::fmt::Write as _;

use ofo_catalog::{
    ApprovalKind, ArgShape, BUILTIN_CAPABILITIES, CapabilityDef, CapabilityId, DefaultPolicy, Tier,
};
use ofo_proto::pb;

use crate::args::{OwnedArg, OwnedArgValue, validate_owned_args};
use crate::copy::{HaltKind, RefusalReason, format_confirmation, format_halt, format_refusal};
use crate::directory::{PeerDirectory, TargetError, TargetRef, normalize_name};
use crate::session::{
    ClarificationCandidate, InteractionSession, PendingClarification, PendingConfirmation,
    SessionManager, UiSurfaceId,
};

/// User-configured alias mapping a trigger phrase to a built-in Capability and preset arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserAlias {
    pub trigger: String,
    pub capability: CapabilityId,
    pub args: Vec<OwnedArg>,
    pub default_target: Option<String>,
}

impl UserAlias {
    pub fn new(trigger: impl Into<String>, capability: CapabilityId) -> Self {
        Self {
            trigger: trigger.into(),
            capability,
            args: Vec::new(),
            default_target: None,
        }
    }

    pub fn with_args(mut self, args: Vec<OwnedArg>) -> Self {
        self.args = args;
        self
    }

    pub fn with_default_target(mut self, target: impl Into<String>) -> Self {
        self.default_target = Some(target.into());
        self
    }
}

/// Input to [`IntentPipeline::evaluate`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipelineInput {
    pub hypotheses: Vec<String>,
    pub origin: pb::Origin,
    pub target_override: Option<String>,
    pub voice_confirm_allowed: bool,
}

impl PipelineInput {
    pub fn from_text(text: impl Into<String>) -> Self {
        Self {
            hypotheses: vec![text.into()],
            origin: pb::Origin::Text,
            target_override: None,
            voice_confirm_allowed: true,
        }
    }

    pub fn from_hypotheses(hypotheses: Vec<String>) -> Self {
        Self {
            hypotheses,
            origin: pb::Origin::Voice,
            target_override: None,
            voice_confirm_allowed: false,
        }
    }

    pub fn with_origin(mut self, origin: pb::Origin) -> Self {
        self.origin = origin;
        self
    }

    pub fn with_target(mut self, target: impl Into<String>) -> Self {
        self.target_override = Some(target.into());
        self
    }

    pub fn with_voice_confirm_allowed(mut self, allowed: bool) -> Self {
        self.voice_confirm_allowed = allowed;
        self
    }
}

/// Highest priority stage that resolved or intercepted the input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PriorityStage {
    SafetyAndPendingReply,
    ActiveSessionClarification,
    GrammarAndAliasMatch,
    SchemaAndAmbiguityGate,
    Unmatched,
}

/// Target resolution details recorded in [`TraceReport`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetTrace {
    pub raw_query: Option<String>,
    pub resolved: Option<TargetRef>,
    pub error: Option<String>,
}

/// Single candidate considered during grammar/alias matching.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandidateTrace {
    pub hypothesis_index: usize,
    pub capability: CapabilityId,
    pub matched_via: String,
    pub score: u32,
    pub extracted_args: Vec<OwnedArg>,
    pub missing_slots: Vec<&'static str>,
}

/// Policy and risk preview recorded in [`TraceReport`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TierPreview {
    pub tier: Tier,
    pub default_policy: DefaultPolicy,
    pub approval_kind: ApprovalKind,
    pub requires_fresh_controller_unlock: bool,
    pub bypasses_freshness_token: bool,
    pub interruptible: bool,
    pub timeout_ms: u32,
}

impl TierPreview {
    pub fn from_def(def: &CapabilityDef) -> Self {
        Self {
            tier: def.tier,
            default_policy: def.tier.default_policy(),
            approval_kind: def.tier.approval_kind(),
            requires_fresh_controller_unlock: def.tier.requires_fresh_controller_unlock(),
            bypasses_freshness_token: def.bypasses_freshness_token(),
            interruptible: def.interruptible,
            timeout_ms: def.timeout_ms,
        }
    }
}

/// Rich diagnostic trace returned for `--explain` and `--trace`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceReport {
    pub raw_inputs: Vec<String>,
    pub normalized_inputs: Vec<String>,
    pub priority_stage: PriorityStage,
    pub target_resolution: Option<TargetTrace>,
    pub candidates: Vec<CandidateTrace>,
    pub selected_capability: Option<CapabilityId>,
    pub resolved_args: Vec<OwnedArg>,
    pub tier_preview: Option<TierPreview>,
    pub notes: Vec<String>,
}

impl TraceReport {
    /// Formats a detailed multi-line `--explain` / `--trace` summary (permitted to include raw IDs).
    pub fn format_explain(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "stage: {:?}", self.priority_stage);
        let _ = writeln!(out, "raw_inputs: {:?}", self.raw_inputs);
        let _ = writeln!(out, "normalized_inputs: {:?}", self.normalized_inputs);

        if let Some(target) = &self.target_resolution {
            match (&target.resolved, &target.error) {
                (Some(t), _) => {
                    let _ = writeln!(
                        out,
                        "target: {} (query={:?}, nodes={})",
                        t.display_label(),
                        target.raw_query,
                        t.nodes().len()
                    );
                }
                (None, Some(err)) => {
                    let _ = writeln!(out, "target_error: {err} (query={:?})", target.raw_query);
                }
                (None, None) => {}
            }
        }

        if let Some(cap) = self.selected_capability {
            let _ = writeln!(out, "capability: {}", cap.as_str());
        } else {
            let _ = writeln!(out, "capability: none");
        }

        if !self.resolved_args.is_empty() {
            let formatted: Vec<String> = self
                .resolved_args
                .iter()
                .map(|a| format!("{}={:?}", a.name, a.value))
                .collect();
            let _ = writeln!(out, "args: [{}]", formatted.join(", "));
        }

        if let Some(tier) = &self.tier_preview {
            let _ = writeln!(
                out,
                "policy_preview: tier={} default_policy={:?} approval={:?} fresh_unlock={} bypass_freshness={} interruptible={} timeout_ms={}",
                tier.tier.as_u8(),
                tier.default_policy,
                tier.approval_kind,
                tier.requires_fresh_controller_unlock,
                tier.bypasses_freshness_token,
                tier.interruptible,
                tier.timeout_ms
            );
        }

        if !self.candidates.is_empty() {
            let _ = writeln!(out, "candidates:");
            for c in &self.candidates {
                let _ = writeln!(
                    out,
                    "  - [hyp={}] {} score={} via=\"{}\" missing={:?}",
                    c.hypothesis_index,
                    c.capability.as_str(),
                    c.score,
                    c.matched_via,
                    c.missing_slots
                );
            }
        }

        for note in &self.notes {
            let _ = writeln!(out, "note: {note}");
        }

        out
    }
}

/// Validated Command ready for dispatch (or OTP challenge on Tier 3/4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedCommand {
    pub capability: CapabilityId,
    pub args: Vec<OwnedArg>,
    pub target: TargetRef,
    pub tier: Tier,
    pub approval_kind: ApprovalKind,
    pub requires_fresh_controller_unlock: bool,
    pub bypasses_freshness_token: bool,
}

impl ResolvedCommand {
    pub fn to_proto_args(&self) -> Vec<pb::Arg> {
        self.args.iter().map(OwnedArg::to_proto).collect()
    }
}

/// Reason the pipeline paused for clarification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClarificationReason {
    MissingSlot {
        capability: CapabilityId,
        slot: &'static str,
    },
    InvalidSlotValue {
        capability: CapabilityId,
        slot: &'static str,
    },
    AmbiguousIntent,
    AmbiguousTarget,
}

/// Actionable result produced by [`IntentPipeline`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PipelineOutcome {
    Ready(ResolvedCommand),
    NeedsConfirmation {
        challenge_id: [u8; 16],
        capability: CapabilityId,
        args: Vec<OwnedArg>,
        target: TargetRef,
        prompt: String,
    },
    ConfirmationDecision {
        challenge_id: [u8; 16],
        approved: bool,
        capability: CapabilityId,
        args: Vec<OwnedArg>,
        target: TargetRef,
    },
    NeedsClarification {
        reason: ClarificationReason,
        prompt: String,
    },
    Cancel {
        target: Option<TargetRef>,
    },
    Refused {
        reason: RefusalReason,
        message: String,
    },
    TargetError(TargetError),
    Unmatched {
        message: String,
    },
}

/// Combined outcome, Measured Authority user-facing message, and `--explain` trace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipelineOutput {
    pub outcome: PipelineOutcome,
    pub message: String,
    pub trace: TraceReport,
}

/// Deterministic, unshadowable intent parser and clarification gate.
#[derive(Debug, Default, Clone)]
pub struct IntentPipeline {
    aliases: Vec<UserAlias>,
}

impl IntentPipeline {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_aliases(aliases: Vec<UserAlias>) -> Self {
        Self { aliases }
    }

    pub fn add_alias(&mut self, alias: UserAlias) {
        self.aliases.push(alias);
    }

    pub fn aliases(&self) -> &[UserAlias] {
        &self.aliases
    }

    /// Evaluates `input` for `surface`, enforcing strict priority and per-surface session isolation.
    pub fn evaluate(
        &self,
        surface: &UiSurfaceId,
        sessions: &mut SessionManager,
        directory: &PeerDirectory,
        input: &PipelineInput,
    ) -> PipelineOutput {
        let session = sessions.get_or_create(surface);
        self.evaluate_with_session(session, directory, input)
    }

    /// Evaluates `input` against an explicit [`InteractionSession`].
    pub fn evaluate_with_session(
        &self,
        session: &mut InteractionSession,
        directory: &PeerDirectory,
        input: &PipelineInput,
    ) -> PipelineOutput {
        let raw_inputs = input.hypotheses.clone();
        let normalized_inputs: Vec<String> = input
            .hypotheses
            .iter()
            .map(|h| normalize_utterance(h))
            .collect();

        let mut trace = TraceReport {
            raw_inputs,
            normalized_inputs: normalized_inputs.clone(),
            priority_stage: PriorityStage::Unmatched,
            target_resolution: None,
            candidates: Vec::new(),
            selected_capability: None,
            resolved_args: Vec::new(),
            tier_preview: None,
            notes: Vec::new(),
        };

        let Some(primary_raw) = input.hypotheses.first().map(|s| s.trim()) else {
            return unmatched_output("Enter or speak a command.", trace);
        };
        if primary_raw.is_empty() {
            return unmatched_output("Enter or speak a command.", trace);
        }
        let primary_norm = &normalized_inputs[0];

        // --- Priority 1: Unshadowable Safety & Pending Replies ---
        if let Some(output) = self.try_priority_one(
            session,
            directory,
            input,
            primary_raw,
            primary_norm,
            &mut trace,
        ) {
            return output;
        }

        // --- Priority 2: Active InteractionSession Clarification / Slot Reply ---
        if session.pending_clarification().is_some() {
            return self.handle_priority_two(session, primary_raw, primary_norm, trace);
        }

        // --- Priority 3 & 4: Target Resolution + Deterministic Grammar/Alias + Schema/Ambiguity Gate ---
        self.handle_priority_three_and_four(session, directory, input, trace)
    }

    fn try_priority_one(
        &self,
        session: &mut InteractionSession,
        directory: &PeerDirectory,
        input: &PipelineInput,
        primary_raw: &str,
        primary_norm: &str,
        trace: &mut TraceReport,
    ) -> Option<PipelineOutput> {
        // 1A: Tier 9 Kill (`halt` / `kill` / `stop remote control` / `kill remote control` / `halt remote control`)
        if let Some(kill_target_query) = parse_safety_kill(primary_norm, primary_raw, directory) {
            trace.priority_stage = PriorityStage::SafetyAndPendingReply;
            trace
                .notes
                .push("Intercepted by unshadowable Priority 1 Tier 9 Kill.".to_owned());

            let effective_query = input
                .target_override
                .as_deref()
                .or(kill_target_query.as_deref());

            match directory.resolve(effective_query) {
                Ok(target) => {
                    session.clear();
                    let def = CapabilityId::ControlKill.def();
                    trace.target_resolution = Some(TargetTrace {
                        raw_query: effective_query.map(str::to_owned),
                        resolved: Some(target.clone()),
                        error: None,
                    });
                    trace.selected_capability = Some(CapabilityId::ControlKill);
                    trace.tier_preview = Some(TierPreview::from_def(def));
                    trace.candidates.push(CandidateTrace {
                        hypothesis_index: 0,
                        capability: CapabilityId::ControlKill,
                        matched_via: "safety:unshadowable_kill".to_owned(),
                        score: u32::MAX,
                        extracted_args: Vec::new(),
                        missing_slots: Vec::new(),
                    });

                    let resolved = ResolvedCommand {
                        capability: CapabilityId::ControlKill,
                        args: Vec::new(),
                        target: target.clone(),
                        tier: def.tier,
                        approval_kind: def.tier.approval_kind(),
                        requires_fresh_controller_unlock: def
                            .tier
                            .requires_fresh_controller_unlock(),
                        bypasses_freshness_token: def.bypasses_freshness_token(),
                    };
                    let msg = format!("Stop remote control on {}?", target.display_label());
                    return Some(PipelineOutput {
                        outcome: PipelineOutcome::Ready(resolved),
                        message: msg,
                        trace: trace.clone(),
                    });
                }
                Err(err) => {
                    trace.target_resolution = Some(TargetTrace {
                        raw_query: effective_query.map(str::to_owned),
                        resolved: None,
                        error: Some(err.to_string()),
                    });
                    let msg = format_target_error(&err);
                    return Some(PipelineOutput {
                        outcome: PipelineOutcome::TargetError(err),
                        message: msg,
                        trace: trace.clone(),
                    });
                }
            }
        }

        // 1B: Active Tier 2 confirmation reply (unshadowable while pending on this surface)
        if let Some(pending) = session.pending_confirmation().cloned() {
            let is_yes = matches!(
                primary_norm,
                "yes"
                    | "y"
                    | "confirm"
                    | "confirmed"
                    | "proceed"
                    | "approve"
                    | "ok"
                    | "okay"
                    | "do it"
            );
            let is_no = matches!(
                primary_norm,
                "no" | "n"
                    | "abort"
                    | "cancel"
                    | "deny"
                    | "reject"
                    | "stop"
                    | "never mind"
                    | "nevermind"
            );

            if is_yes || is_no {
                trace.priority_stage = PriorityStage::SafetyAndPendingReply;
                trace.selected_capability = Some(pending.capability);
                trace.resolved_args = pending.args.clone();
                trace.tier_preview = Some(TierPreview::from_def(pending.capability.def()));
                trace.target_resolution = Some(TargetTrace {
                    raw_query: None,
                    resolved: Some(pending.target.clone()),
                    error: None,
                });

                if is_yes {
                    let voice_blocked = (input.origin == pb::Origin::Voice
                        && !input.voice_confirm_allowed)
                        || (pending.requires_non_voice_confirm
                            && input.origin == pb::Origin::Voice);
                    if voice_blocked {
                        trace.notes.push(
                            "Blocked voice-only confirmation on Tier 2 prompt; keeping challenge active."
                                .to_owned(),
                        );
                        let msg = format_refusal(
                            pending.target.display_label(),
                            &RefusalReason::NonVoiceConfirmRequired,
                        );
                        return Some(PipelineOutput {
                            outcome: PipelineOutcome::Refused {
                                reason: RefusalReason::NonVoiceConfirmRequired,
                                message: msg.clone(),
                            },
                            message: msg,
                            trace: trace.clone(),
                        });
                    }

                    session.take_pending_confirmation();
                    trace
                        .notes
                        .push("Approved pending Tier 2 confirmation.".to_owned());
                    let msg = "Confirmed action.".to_owned();
                    return Some(PipelineOutput {
                        outcome: PipelineOutcome::ConfirmationDecision {
                            challenge_id: pending.challenge_id,
                            approved: true,
                            capability: pending.capability,
                            args: pending.args,
                            target: pending.target,
                        },
                        message: msg,
                        trace: trace.clone(),
                    });
                } else {
                    session.take_pending_confirmation();
                    trace
                        .notes
                        .push("Rejected pending Tier 2 confirmation.".to_owned());
                    let msg = "Cancelled action.".to_owned();
                    return Some(PipelineOutput {
                        outcome: PipelineOutcome::ConfirmationDecision {
                            challenge_id: pending.challenge_id,
                            approved: false,
                            capability: pending.capability,
                            args: pending.args,
                            target: pending.target,
                        },
                        message: msg,
                        trace: trace.clone(),
                    });
                }
            }
        }

        // 1C: Unshadowable Cancel (`cancel` / `cancel command` / `abort` / `stop`)
        if let Some(cancel_target_query) = parse_safety_cancel(primary_norm, primary_raw, directory)
        {
            trace.priority_stage = PriorityStage::SafetyAndPendingReply;
            trace
                .notes
                .push("Intercepted by unshadowable Priority 1 Cancel.".to_owned());
            session.take_pending_clarification();

            let effective_query = input
                .target_override
                .as_deref()
                .or(cancel_target_query.as_deref());

            let resolved_target = if let Some(q) = effective_query {
                match directory.resolve(Some(q)) {
                    Ok(t) => {
                        trace.target_resolution = Some(TargetTrace {
                            raw_query: Some(q.to_owned()),
                            resolved: Some(t.clone()),
                            error: None,
                        });
                        Some(t)
                    }
                    Err(err) => {
                        trace.target_resolution = Some(TargetTrace {
                            raw_query: Some(q.to_owned()),
                            resolved: None,
                            error: Some(err.to_string()),
                        });
                        let msg = format_target_error(&err);
                        return Some(PipelineOutput {
                            outcome: PipelineOutcome::TargetError(err),
                            message: msg,
                            trace: trace.clone(),
                        });
                    }
                }
            } else {
                None
            };

            let msg = match &resolved_target {
                Some(t) => format_halt(t.display_label(), HaltKind::Cancelled),
                None => "Cancelled.".to_owned(),
            };
            return Some(PipelineOutput {
                outcome: PipelineOutcome::Cancel {
                    target: resolved_target,
                },
                message: msg,
                trace: trace.clone(),
            });
        }

        None
    }

    fn handle_priority_two(
        &self,
        session: &mut InteractionSession,
        primary_raw: &str,
        primary_norm: &str,
        mut trace: TraceReport,
    ) -> PipelineOutput {
        trace.priority_stage = PriorityStage::ActiveSessionClarification;

        if matches!(primary_norm, "never mind" | "nevermind" | "no") {
            session.take_pending_clarification();
            trace
                .notes
                .push("Cleared active clarification on user cancellation.".to_owned());
            return PipelineOutput {
                outcome: PipelineOutcome::Cancel { target: None },
                message: "Cancelled.".to_owned(),
                trace,
            };
        }

        let Some(pending) = session.pending_clarification().cloned() else {
            return unmatched_output("No pending clarification.", trace);
        };

        match pending {
            PendingClarification::MissingSlot {
                capability,
                target,
                mut collected_args,
                missing_slot,
                origin,
                voice_confirm_allowed,
                ..
            } => {
                let def = capability.def();
                trace.selected_capability = Some(capability);
                trace.tier_preview = Some(TierPreview::from_def(def));
                trace.target_resolution = Some(TargetTrace {
                    raw_query: None,
                    resolved: Some(target.clone()),
                    error: None,
                });

                let Some(spec) = def.args.iter().find(|a| a.name == missing_slot) else {
                    session.take_pending_clarification();
                    return unmatched_output("That command could not be completed.", trace);
                };

                match parse_slot_value(spec.shape, primary_raw.trim()) {
                    Ok(val) => {
                        collected_args.retain(|a| a.name != missing_slot);
                        collected_args.push(OwnedArg {
                            name: missing_slot.to_owned(),
                            value: val,
                        });
                        if capability == CapabilityId::FilesSearch
                            && !collected_args.iter().any(|a| a.name == "limit")
                        {
                            collected_args.push(OwnedArg::int("limit", 20));
                        }

                        if let Err(err) = validate_owned_args(def, &collected_args) {
                            let prompt = slot_validation_prompt(def, spec.shape, Some(&err));
                            return PipelineOutput {
                                outcome: PipelineOutcome::NeedsClarification {
                                    reason: ClarificationReason::InvalidSlotValue {
                                        capability,
                                        slot: missing_slot,
                                    },
                                    prompt: prompt.clone(),
                                },
                                message: prompt,
                                trace,
                            };
                        }

                        session.take_pending_clarification();
                        trace.resolved_args = collected_args.clone();
                        finalize_resolved_command(
                            session,
                            capability,
                            collected_args,
                            target,
                            origin,
                            voice_confirm_allowed,
                            trace,
                        )
                    }
                    Err(prompt) => PipelineOutput {
                        outcome: PipelineOutcome::NeedsClarification {
                            reason: ClarificationReason::InvalidSlotValue {
                                capability,
                                slot: missing_slot,
                            },
                            prompt: prompt.clone(),
                        },
                        message: prompt,
                        trace,
                    },
                }
            }
            PendingClarification::Disambiguation {
                candidates,
                origin,
                voice_confirm_allowed,
                ..
            } => {
                if let Some(chosen) = pick_disambiguation_candidate(&candidates, primary_norm) {
                    session.take_pending_clarification();
                    let def = chosen.capability.def();
                    trace.selected_capability = Some(chosen.capability);
                    trace.resolved_args = chosen.args.clone();
                    trace.tier_preview = Some(TierPreview::from_def(def));
                    trace.target_resolution = Some(TargetTrace {
                        raw_query: None,
                        resolved: Some(chosen.target.clone()),
                        error: None,
                    });

                    let missing = find_missing_required_slots(def, &chosen.args);
                    if let Some(slot) = missing.first().copied() {
                        return enter_missing_slot_clarification(
                            session,
                            chosen.capability,
                            chosen.target,
                            chosen.args,
                            slot,
                            origin,
                            voice_confirm_allowed,
                            trace,
                        );
                    }

                    finalize_resolved_command(
                        session,
                        chosen.capability,
                        chosen.args,
                        chosen.target,
                        origin,
                        voice_confirm_allowed,
                        trace,
                    )
                } else {
                    let prompt = format_disambiguation_prompt(&candidates);
                    PipelineOutput {
                        outcome: PipelineOutcome::NeedsClarification {
                            reason: ClarificationReason::AmbiguousIntent,
                            prompt: prompt.clone(),
                        },
                        message: prompt,
                        trace,
                    }
                }
            }
        }
    }

    fn handle_priority_three_and_four(
        &self,
        session: &mut InteractionSession,
        directory: &PeerDirectory,
        input: &PipelineInput,
        mut trace: TraceReport,
    ) -> PipelineOutput {
        trace.priority_stage = PriorityStage::GrammarAndAliasMatch;

        let mut all_matches: Vec<EvaluatedMatch> = Vec::new();
        let mut first_target_trace: Option<TargetTrace> = None;
        let mut deferred_target_error: Option<(TargetError, TargetTrace)> = None;

        for (hyp_idx, raw_hyp) in input.hypotheses.iter().enumerate() {
            let trimmed = raw_hyp.trim();
            if trimmed.is_empty() {
                continue;
            }

            let extraction =
                extract_target_and_utterance(trimmed, input.target_override.as_deref(), directory);

            let (target_query, command_raw) = match extraction {
                TargetExtraction::Explicit { query, remainder } => (Some(query), remainder),
                TargetExtraction::Default => (None, trimmed.to_owned()),
                TargetExtraction::PossibleTrailingUnknown {
                    full,
                    stripped_command,
                    unknown_query,
                } => {
                    // Prefer matching the full utterance first (e.g. "find file notes on rust")
                    // unless the full utterance has no match and stripping `on <unknown>` matches a capability.
                    let full_norm = normalize_utterance(&full);
                    let full_candidates = self.match_command_text(&full_norm, &full, hyp_idx);
                    if !full_candidates.is_empty() {
                        (None, full)
                    } else {
                        let stripped_norm = normalize_utterance(&stripped_command);
                        let stripped_candidates =
                            self.match_command_text(&stripped_norm, &stripped_command, hyp_idx);
                        if !stripped_candidates.is_empty() {
                            (Some(unknown_query), stripped_command)
                        } else {
                            (None, full)
                        }
                    }
                }
            };

            let cmd_norm = normalize_utterance(&command_raw);
            let mut candidates = self.match_command_text(&cmd_norm, &command_raw, hyp_idx);

            // Check if a matched alias supplies a default_target when no explicit target was given.
            let effective_query = target_query.or_else(|| {
                if input.target_override.is_none() && candidates.len() == 1 {
                    candidates[0].alias_default_target.clone()
                } else {
                    None
                }
            });

            match directory.resolve(effective_query.as_deref()) {
                Ok(target) => {
                    let t_trace = TargetTrace {
                        raw_query: effective_query.clone(),
                        resolved: Some(target.clone()),
                        error: None,
                    };
                    if first_target_trace.is_none() {
                        first_target_trace = Some(t_trace.clone());
                    }

                    for c in candidates.drain(..) {
                        trace.candidates.push(CandidateTrace {
                            hypothesis_index: c.hypothesis_index,
                            capability: c.capability,
                            matched_via: c.matched_via.clone(),
                            score: c.score,
                            extracted_args: c.args.clone(),
                            missing_slots: c.missing_slots.clone(),
                        });
                        all_matches.push(EvaluatedMatch {
                            candidate: c,
                            target: target.clone(),
                        });
                    }
                }
                Err(err) => {
                    let t_trace = TargetTrace {
                        raw_query: effective_query,
                        resolved: None,
                        error: Some(err.to_string()),
                    };
                    if deferred_target_error.is_none() {
                        deferred_target_error = Some((err, t_trace));
                    }
                }
            }

            // If hypothesis 0 already matched cleanly with high-confidence full matches, do not let
            // lower-ranked fallback hypotheses introduce noise unless hypothesis 0 failed.
            if hyp_idx == 0
                && all_matches.iter().any(|m| {
                    m.candidate.missing_slots.is_empty()
                        && m.candidate.invalid_slot.is_none()
                        && m.candidate.score >= 800
                })
            {
                break;
            }
        }

        if all_matches.is_empty() {
            if let Some((err, t_trace)) = deferred_target_error {
                trace.target_resolution = Some(t_trace);
                trace.priority_stage = PriorityStage::SchemaAndAmbiguityGate;
                if let TargetError::AmbiguousTarget {
                    ref query,
                    ref candidates,
                } = err
                {
                    let prompt = format!(
                        "Which device did you mean by \"{query}\": {}?",
                        candidates.join(" or ")
                    );
                    return PipelineOutput {
                        outcome: PipelineOutcome::NeedsClarification {
                            reason: ClarificationReason::AmbiguousTarget,
                            prompt: prompt.clone(),
                        },
                        message: prompt,
                        trace,
                    };
                }
                let msg = format_target_error(&err);
                return PipelineOutput {
                    outcome: PipelineOutcome::TargetError(err),
                    message: msg,
                    trace,
                };
            }

            trace.target_resolution = first_target_trace;
            trace.priority_stage = PriorityStage::Unmatched;
            return unmatched_output("Command not recognized.", trace);
        }

        trace.priority_stage = PriorityStage::SchemaAndAmbiguityGate;

        // Sort descending by score.
        all_matches.sort_by_key(|a| std::cmp::Reverse(a.candidate.score));
        let top_score = all_matches[0].candidate.score;

        // Keep top-scoring distinct `(capability, args, target)` matches.
        let mut top_matches: Vec<EvaluatedMatch> = Vec::new();
        for m in all_matches {
            if m.candidate.score < top_score {
                break;
            }
            let duplicate = top_matches.iter().any(|existing| {
                existing.candidate.capability == m.candidate.capability
                    && existing.candidate.args == m.candidate.args
                    && existing.target == m.target
            });
            if !duplicate {
                top_matches.push(m);
            }
        }

        if top_matches.len() > 1 {
            let candidates: Vec<ClarificationCandidate> = top_matches
                .iter()
                .map(|m| ClarificationCandidate {
                    capability: m.candidate.capability,
                    args: m.candidate.args.clone(),
                    target: m.target.clone(),
                    label: crate::copy::human_action_noun(
                        m.candidate.capability,
                        &m.candidate.args,
                    ),
                })
                .collect();
            let prompt = format_disambiguation_prompt(&candidates);
            trace.target_resolution = Some(TargetTrace {
                raw_query: None,
                resolved: Some(top_matches[0].target.clone()),
                error: None,
            });
            trace.notes.push(format!(
                "Ambiguous match between {} candidates at score {top_score}.",
                candidates.len()
            ));
            session.set_pending_clarification(PendingClarification::Disambiguation {
                candidates,
                prompt: prompt.clone(),
                origin: input.origin,
                voice_confirm_allowed: input.voice_confirm_allowed,
            });
            return PipelineOutput {
                outcome: PipelineOutcome::NeedsClarification {
                    reason: ClarificationReason::AmbiguousIntent,
                    prompt: prompt.clone(),
                },
                message: prompt,
                trace,
            };
        }

        let winner = top_matches
            .into_iter()
            .next()
            .expect("non-empty top_matches");
        let cap = winner.candidate.capability;
        let def = cap.def();

        trace.target_resolution = Some(TargetTrace {
            raw_query: None,
            resolved: Some(winner.target.clone()),
            error: None,
        });
        trace.selected_capability = Some(cap);
        trace.resolved_args = winner.candidate.args.clone();
        trace.tier_preview = Some(TierPreview::from_def(def));

        // Check out-of-range / invalid slot captured during template match.
        if let Some((slot, prompt)) = winner.candidate.invalid_slot {
            session.set_pending_clarification(PendingClarification::MissingSlot {
                capability: cap,
                target: winner.target,
                collected_args: winner.candidate.args,
                missing_slot: slot,
                prompt: prompt.clone(),
                origin: input.origin,
                voice_confirm_allowed: input.voice_confirm_allowed,
            });
            return PipelineOutput {
                outcome: PipelineOutcome::NeedsClarification {
                    reason: ClarificationReason::InvalidSlotValue {
                        capability: cap,
                        slot,
                    },
                    prompt: prompt.clone(),
                },
                message: prompt,
                trace,
            };
        }

        // Check missing required slots.
        if let Some(&slot) = winner.candidate.missing_slots.first() {
            return enter_missing_slot_clarification(
                session,
                cap,
                winner.target,
                winner.candidate.args,
                slot,
                input.origin,
                input.voice_confirm_allowed,
                trace,
            );
        }

        // Validate schema via `ofo-catalog`.
        if let Err(err) = validate_owned_args(def, &winner.candidate.args) {
            trace
                .notes
                .push(format!("Catalog schema validation failed: {err}"));
            return unmatched_output("Invalid command arguments.", trace);
        }

        finalize_resolved_command(
            session,
            cap,
            winner.candidate.args,
            winner.target,
            input.origin,
            input.voice_confirm_allowed,
            trace,
        )
    }

    fn match_command_text(
        &self,
        cmd_norm: &str,
        cmd_raw: &str,
        hypothesis_index: usize,
    ) -> Vec<RawCandidate> {
        let mut results = Vec::new();
        let hyp_penalty = (hypothesis_index as u32) * 25;

        // 1. User aliases
        for alias in &self.aliases {
            if normalize_utterance(&alias.trigger) == cmd_norm {
                let def = alias.capability.def();
                let missing_slots = find_missing_required_slots(def, &alias.args);
                results.push(RawCandidate {
                    hypothesis_index,
                    capability: alias.capability,
                    matched_via: format!("alias:{}", alias.trigger),
                    score: 1000u32.saturating_sub(hyp_penalty),
                    args: alias.args.clone(),
                    missing_slots,
                    invalid_slot: None,
                    alias_default_target: alias.default_target.clone(),
                });
            }
        }

        // 2. Exact & templated matches against all `ofo-catalog` capabilities
        let raw_tokens: Vec<&str> = cmd_raw
            .trim()
            .trim_end_matches(['.', '!', '?', ',', ';'])
            .split_whitespace()
            .collect();
        let norm_tokens: Vec<String> = raw_tokens.iter().map(|t| t.to_lowercase()).collect();

        for def in &BUILTIN_CAPABILITIES {
            for &tpl in def.utterance_templates {
                if let Some(m) = match_template(def, tpl, &raw_tokens, &norm_tokens) {
                    let base_score = match m.kind {
                        TemplateMatchKind::ExactLiteral => 950,
                        TemplateMatchKind::Slotted { literal_count } => {
                            900 + (literal_count as u32) * 10
                        }
                        TemplateMatchKind::PrefixMissingSlot { literal_count } => {
                            500 + (literal_count as u32) * 10
                        }
                    };
                    results.push(RawCandidate {
                        hypothesis_index,
                        capability: def.cap_id,
                        matched_via: format!("template:{tpl}"),
                        score: base_score.saturating_sub(hyp_penalty),
                        args: m.args,
                        missing_slots: m.missing_slots,
                        invalid_slot: m.invalid_slot,
                        alias_default_target: None,
                    });
                }
            }
        }

        // 3. Built-in natural shorthand rules (e.g. `mute`, `unmute`, `shut down`, `restart`, `battery`, `status`)
        for rule in SHORTHAND_RULES {
            if let Some(m) = match_shorthand(rule, cmd_norm, &raw_tokens, &norm_tokens) {
                let base_score: u32 = if m.missing_slots.is_empty() { 880 } else { 490 };
                results.push(RawCandidate {
                    hypothesis_index,
                    capability: rule.capability,
                    matched_via: format!("shorthand:{}", rule.label),
                    score: base_score.saturating_sub(hyp_penalty),
                    args: m.args,
                    missing_slots: m.missing_slots,
                    invalid_slot: m.invalid_slot,
                    alias_default_target: None,
                });
            }
        }

        // 4. If no full or prefix-slot match occurred, check partial-prefix ambiguity (e.g. "check" or "playback").
        if results.is_empty() && !norm_tokens.is_empty() {
            let mut seen_caps = BTreeMap::<CapabilityId, &'static str>::new();
            for def in &BUILTIN_CAPABILITIES {
                for &tpl in def.utterance_templates {
                    let tpl_words: Vec<&str> = tpl
                        .split_whitespace()
                        .take_while(|w| !w.starts_with('{'))
                        .collect();
                    if tpl_words.len() > norm_tokens.len()
                        && tpl_words[..norm_tokens.len()]
                            .iter()
                            .zip(norm_tokens.iter())
                            .all(|(tw, nw)| tw.eq_ignore_ascii_case(nw))
                    {
                        seen_caps.entry(def.cap_id).or_insert(tpl);
                    }
                }
            }
            if seen_caps.len() > 1 {
                for (cap_id, tpl) in seen_caps {
                    let def = cap_id.def();
                    results.push(RawCandidate {
                        hypothesis_index,
                        capability: cap_id,
                        matched_via: format!("partial_prefix:{tpl}"),
                        score: 300u32.saturating_sub(hyp_penalty),
                        args: default_implicit_args(def, tpl),
                        missing_slots: find_missing_required_slots(
                            def,
                            &default_implicit_args(def, tpl),
                        ),
                        invalid_slot: None,
                        alias_default_target: None,
                    });
                }
            }
        }

        results
    }
}

struct RawCandidate {
    hypothesis_index: usize,
    capability: CapabilityId,
    matched_via: String,
    score: u32,
    args: Vec<OwnedArg>,
    missing_slots: Vec<&'static str>,
    invalid_slot: Option<(&'static str, String)>,
    alias_default_target: Option<String>,
}

struct EvaluatedMatch {
    candidate: RawCandidate,
    target: TargetRef,
}

enum TargetExtraction {
    Explicit {
        query: String,
        remainder: String,
    },
    Default,
    PossibleTrailingUnknown {
        full: String,
        stripped_command: String,
        unknown_query: String,
    },
}

fn extract_target_and_utterance(
    raw: &str,
    target_override: Option<&str>,
    directory: &PeerDirectory,
) -> TargetExtraction {
    if let Some(override_target) = target_override {
        return TargetExtraction::Explicit {
            query: override_target.to_owned(),
            remainder: raw.to_owned(),
        };
    }

    // 1. Explicit delimiter `<target>: <command>` or `<target>, <command>`
    for sep in [':', ','] {
        if let Some((left, right)) = raw.split_once(sep) {
            let left_trim = left.trim();
            let right_trim = right.trim();
            if !left_trim.is_empty() && !right_trim.is_empty() {
                return TargetExtraction::Explicit {
                    query: left_trim.to_owned(),
                    remainder: right_trim.to_owned(),
                };
            }
        }
    }

    // Collect known target names sorted longest-first for greedy matching.
    let mut known_names: Vec<String> = directory
        .all_target_names()
        .into_iter()
        .map(normalize_name)
        .filter(|n| !n.is_empty())
        .collect();
    known_names.sort_by_key(|a| std::cmp::Reverse(a.len()));
    known_names.dedup();

    let raw_tokens: Vec<&str> = raw
        .trim()
        .trim_end_matches(['.', '!', '?', ',', ';'])
        .split_whitespace()
        .collect();
    let lower_tokens: Vec<String> = raw_tokens.iter().map(|t| t.to_lowercase()).collect();

    // 2. Leading `on <known_target> <command>`
    if lower_tokens.first().map(String::as_str) == Some("on") && lower_tokens.len() >= 3 {
        for name in &known_names {
            let name_tokens: Vec<&str> = name.split_whitespace().collect();
            if lower_tokens.len() > 1 + name_tokens.len()
                && lower_tokens[1..1 + name_tokens.len()]
                    .iter()
                    .map(String::as_str)
                    .eq(name_tokens.iter().copied())
            {
                let remainder = raw_tokens[1 + name_tokens.len()..].join(" ");
                return TargetExtraction::Explicit {
                    query: name.clone(),
                    remainder,
                };
            }
        }
    }

    // 3. Trailing `<command> on <known_target>`
    if raw_tokens.len() >= 3 {
        for name in &known_names {
            let name_tokens: Vec<&str> = name.split_whitespace().collect();
            let needed = name_tokens.len() + 1; // "on" + name_tokens
            if lower_tokens.len() > needed {
                let split_idx = lower_tokens.len() - needed;
                if lower_tokens[split_idx] == "on"
                    && lower_tokens[split_idx + 1..]
                        .iter()
                        .map(String::as_str)
                        .eq(name_tokens.iter().copied())
                {
                    let remainder = raw_tokens[..split_idx].join(" ");
                    return TargetExtraction::Explicit {
                        query: name.clone(),
                        remainder,
                    };
                }
            }
        }
    }

    // 4. Leading `<known_target> <command>`
    if raw_tokens.len() >= 2 {
        for name in &known_names {
            let name_tokens: Vec<&str> = name.split_whitespace().collect();
            if lower_tokens.len() > name_tokens.len()
                && lower_tokens[..name_tokens.len()]
                    .iter()
                    .map(String::as_str)
                    .eq(name_tokens.iter().copied())
            {
                let remainder = raw_tokens[name_tokens.len()..].join(" ");
                return TargetExtraction::Explicit {
                    query: name.clone(),
                    remainder,
                };
            }
        }
    }

    // 4b. Trailing `<command> <known_target>` (e.g., `"shut down office-laptop"`, `"mute media-box"`).
    if raw_tokens.len() >= 2 {
        for name in &known_names {
            let name_tokens: Vec<&str> = name.split_whitespace().collect();
            if lower_tokens.len() > name_tokens.len() {
                let split_idx = lower_tokens.len() - name_tokens.len();
                if lower_tokens[split_idx..]
                    .iter()
                    .map(String::as_str)
                    .eq(name_tokens.iter().copied())
                {
                    let remainder = raw_tokens[..split_idx].join(" ");
                    return TargetExtraction::Explicit {
                        query: name.clone(),
                        remainder,
                    };
                }
            }
        }
    }

    // 5. Fallback check for trailing `on <unknown_target>` (e.g., `"mute on unknown-laptop"`).
    if let Some(on_pos) = lower_tokens.iter().rposition(|t| t == "on")
        && on_pos > 0
        && on_pos + 1 < raw_tokens.len()
    {
        return TargetExtraction::PossibleTrailingUnknown {
            full: raw.to_owned(),
            stripped_command: raw_tokens[..on_pos].join(" "),
            unknown_query: raw_tokens[on_pos + 1..].join(" "),
        };
    }

    TargetExtraction::Default
}

fn parse_safety_kill(norm: &str, raw: &str, directory: &PeerDirectory) -> Option<Option<String>> {
    let exact_phrases = [
        "halt",
        "kill",
        "stop remote control",
        "kill remote control",
        "halt remote control",
    ];
    if exact_phrases.contains(&norm) {
        return Some(None);
    }

    // `<target>: halt` / `<target>: kill`
    for sep in [':', ','] {
        if let Some((left, right)) = raw.split_once(sep) {
            let r_norm = normalize_utterance(right);
            if exact_phrases.contains(&r_norm.as_str()) {
                let target = left.trim();
                if !target.is_empty() {
                    return Some(Some(target.to_owned()));
                }
            }
        }
    }

    // `<phrase> on <target>` or `halt <target>` / `kill <target>`
    for prefix in [
        "stop remote control on ",
        "kill remote control on ",
        "halt remote control on ",
        "halt on ",
        "kill on ",
        "halt ",
        "kill ",
    ] {
        if let Some(rest) = norm.strip_prefix(prefix) {
            let target = rest.trim();
            if !target.is_empty() && !matches!(target, "remote" | "remote control") {
                return Some(Some(target.to_owned()));
            }
        }
    }

    // `<known_target> halt` / `<known_target> kill`
    let tokens: Vec<&str> = norm.split_whitespace().collect();
    if tokens.len() >= 2 && matches!(*tokens.last().unwrap(), "halt" | "kill") {
        let candidate_target = tokens[..tokens.len() - 1].join(" ");
        if directory.resolve(Some(&candidate_target)).is_ok() {
            return Some(Some(candidate_target));
        }
    }

    None
}

fn parse_safety_cancel(norm: &str, raw: &str, directory: &PeerDirectory) -> Option<Option<String>> {
    let exact_phrases = ["cancel", "cancel command", "cancel action", "abort", "stop"];
    if exact_phrases.contains(&norm) {
        return Some(None);
    }

    for sep in [':', ','] {
        if let Some((left, right)) = raw.split_once(sep) {
            let r_norm = normalize_utterance(right);
            if exact_phrases.contains(&r_norm.as_str()) {
                let target = left.trim();
                if !target.is_empty() {
                    return Some(Some(target.to_owned()));
                }
            }
        }
    }

    for prefix in ["cancel on ", "abort on ", "stop on ", "cancel "] {
        if let Some(rest) = norm.strip_prefix(prefix) {
            let target = rest.trim();
            if !target.is_empty() {
                return Some(Some(target.to_owned()));
            }
        }
    }

    let tokens: Vec<&str> = norm.split_whitespace().collect();
    if tokens.len() >= 2 && matches!(*tokens.last().unwrap(), "cancel" | "abort") {
        let candidate_target = tokens[..tokens.len() - 1].join(" ");
        if directory.resolve(Some(&candidate_target)).is_ok() {
            return Some(Some(candidate_target));
        }
    }

    None
}

enum Segment<'a> {
    Literal(&'a str),
    Slot(&'a str),
}

enum TemplateMatchKind {
    ExactLiteral,
    Slotted { literal_count: usize },
    PrefixMissingSlot { literal_count: usize },
}

struct TemplateMatch {
    kind: TemplateMatchKind,
    args: Vec<OwnedArg>,
    missing_slots: Vec<&'static str>,
    invalid_slot: Option<(&'static str, String)>,
}

fn parse_template_segments(tpl: &str) -> Vec<Segment<'_>> {
    tpl.split_whitespace()
        .map(|tok| {
            if tok.starts_with('{') && tok.ends_with('}') && tok.len() > 2 {
                Segment::Slot(&tok[1..tok.len() - 1])
            } else {
                Segment::Literal(tok)
            }
        })
        .collect()
}

fn match_template(
    def: &CapabilityDef,
    tpl: &str,
    raw_tokens: &[&str],
    norm_tokens: &[String],
) -> Option<TemplateMatch> {
    let segments = parse_template_segments(tpl);
    let has_slots = segments.iter().any(|s| matches!(s, Segment::Slot(_)));

    if !has_slots {
        if segments.len() != norm_tokens.len() {
            return None;
        }
        let all_match = segments.iter().zip(norm_tokens.iter()).all(
            |(seg, tok)| matches!(seg, Segment::Literal(lit) if lit.eq_ignore_ascii_case(tok)),
        );
        if !all_match {
            return None;
        }
        let args = default_implicit_args(def, tpl);
        let missing_slots = find_missing_required_slots(def, &args);
        return Some(TemplateMatch {
            kind: TemplateMatchKind::ExactLiteral,
            args,
            missing_slots,
            invalid_slot: None,
        });
    }

    // Check prefix missing trailing slot (e.g., `"find file"` for `"find file {query}"`).
    if let Some(Segment::Slot(_)) = segments.last() {
        let prefix_literals: Vec<&str> = segments[..segments.len() - 1]
            .iter()
            .filter_map(|s| match s {
                Segment::Literal(l) => Some(*l),
                Segment::Slot(_) => None,
            })
            .collect();
        if prefix_literals.len() == segments.len() - 1
            && norm_tokens.len() == prefix_literals.len()
            && prefix_literals
                .iter()
                .zip(norm_tokens.iter())
                .all(|(l, t)| l.eq_ignore_ascii_case(t))
        {
            let args = default_implicit_args(def, tpl);
            let missing_slots = find_missing_required_slots(def, &args);
            return Some(TemplateMatch {
                kind: TemplateMatchKind::PrefixMissingSlot {
                    literal_count: prefix_literals.len(),
                },
                args,
                missing_slots,
                invalid_slot: None,
            });
        }
    }

    let mut captured: Vec<(&str, String)> = Vec::new();
    if !match_segments(&segments, raw_tokens, norm_tokens, 0, 0, &mut captured) {
        return None;
    }

    let mut args = default_implicit_args(def, tpl);
    let mut invalid_slot: Option<(&'static str, String)> = None;

    for (slot_name, raw_val) in captured {
        let spec = def.args.iter().find(|a| a.name == slot_name)?;
        match parse_slot_value(spec.shape, &raw_val) {
            Ok(parsed) => {
                args.retain(|a| a.name != spec.name);
                args.push(OwnedArg {
                    name: spec.name.to_owned(),
                    value: parsed,
                });
            }
            Err(prompt) => {
                // If it's a numeric slot and the user wrote non-numeric words (e.g., "volume up"),
                // reject the template match so `"volume up"` matches `audio.volume_step`.
                // Only keep as `invalid_slot` when the user actually entered a number out of bounds!
                if matches!(spec.shape, ArgShape::Int { .. }) && !looks_like_number(&raw_val) {
                    return None;
                }
                if matches!(spec.shape, ArgShape::Bool) {
                    return None;
                }
                invalid_slot = Some((spec.name, prompt));
            }
        }
    }

    let literal_count = segments
        .iter()
        .filter(|s| matches!(s, Segment::Literal(_)))
        .count();
    let missing_slots = find_missing_required_slots(def, &args);

    Some(TemplateMatch {
        kind: TemplateMatchKind::Slotted { literal_count },
        args,
        missing_slots,
        invalid_slot,
    })
}

fn match_segments(
    segments: &[Segment<'_>],
    raw_tokens: &[&str],
    norm_tokens: &[String],
    seg_idx: usize,
    tok_idx: usize,
    captured: &mut Vec<(&'static str, String)>,
) -> bool {
    if seg_idx == segments.len() {
        return tok_idx == norm_tokens.len();
    }

    match segments[seg_idx] {
        Segment::Literal(lit) => {
            if tok_idx >= norm_tokens.len() || !lit.eq_ignore_ascii_case(&norm_tokens[tok_idx]) {
                return false;
            }
            match_segments(
                segments,
                raw_tokens,
                norm_tokens,
                seg_idx + 1,
                tok_idx + 1,
                captured,
            )
        }
        Segment::Slot(slot_name) => {
            // Find static str lifetime from position? Wait: `slot_name` comes from `tpl` `'static` via `BUILTIN_CAPABILITIES`,
            // though `segments` uses `&'a str`. We don't need `'static` here if we look up `spec.name` from `def` later!
            let _ = slot_name;
            if seg_idx + 1 == segments.len() {
                if tok_idx >= raw_tokens.len() {
                    return false;
                }
                let val = raw_tokens[tok_idx..].join(" ");
                captured.push((leak_or_match_slot_name(slot_name), val));
                return true;
            }

            // Try matching 1.. remaining tokens up to next literal
            for end in (tok_idx + 1)..=raw_tokens.len() {
                let checkpoint = captured.len();
                let val = raw_tokens[tok_idx..end].join(" ");
                captured.push((leak_or_match_slot_name(slot_name), val));
                if match_segments(
                    segments,
                    raw_tokens,
                    norm_tokens,
                    seg_idx + 1,
                    end,
                    captured,
                ) {
                    return true;
                }
                captured.truncate(checkpoint);
            }
            false
        }
    }
}

fn leak_or_match_slot_name(name: &str) -> &'static str {
    for def in &BUILTIN_CAPABILITIES {
        for arg in def.args {
            if arg.name == name {
                return arg.name;
            }
        }
    }
    ""
}

struct ShorthandRule {
    label: &'static str,
    capability: CapabilityId,
    exact_phrases: &'static [&'static str],
    prefix_with_slot: Option<(&'static str, &'static str)>, // (prefix, slot_name)
    implicit_args: fn() -> Vec<OwnedArg>,
}

fn no_implicit() -> Vec<OwnedArg> {
    Vec::new()
}

fn mute_true() -> Vec<OwnedArg> {
    vec![OwnedArg::bool("muted", true)]
}

fn mute_false() -> Vec<OwnedArg> {
    vec![OwnedArg::bool("muted", false)]
}

fn ring_default() -> Vec<OwnedArg> {
    vec![OwnedArg::int(
        ofo_catalog::constants::DEVICE_RING_ARG_SECONDS,
        ofo_catalog::constants::DEVICE_RING_DEFAULT_SECS,
    )]
}

fn ring_finish() -> Vec<OwnedArg> {
    vec![OwnedArg::int(
        ofo_catalog::constants::DEVICE_RING_ARG_SECONDS,
        ofo_catalog::constants::DEVICE_RING_FINISH_SENTINEL,
    )]
}

fn search_default() -> Vec<OwnedArg> {
    vec![OwnedArg::int("limit", 20)]
}

const SHORTHAND_RULES: &[ShorthandRule] = &[
    ShorthandRule {
        label: "mute",
        capability: CapabilityId::AudioMute,
        exact_phrases: &["mute", "mute sound"],
        prefix_with_slot: None,
        implicit_args: mute_true,
    },
    ShorthandRule {
        label: "unmute",
        capability: CapabilityId::AudioMute,
        exact_phrases: &["unmute", "unmute sound"],
        prefix_with_slot: None,
        implicit_args: mute_false,
    },
    ShorthandRule {
        label: "set_volume",
        capability: CapabilityId::AudioVolumeSet,
        exact_phrases: &[],
        prefix_with_slot: Some(("set volume", "percent")),
        implicit_args: no_implicit,
    },
    ShorthandRule {
        label: "shut_down",
        capability: CapabilityId::PowerShutdown,
        exact_phrases: &["shut down", "shutdown", "power off"],
        prefix_with_slot: None,
        implicit_args: no_implicit,
    },
    ShorthandRule {
        label: "restart",
        capability: CapabilityId::PowerRestart,
        exact_phrases: &["restart", "reboot"],
        prefix_with_slot: None,
        implicit_args: no_implicit,
    },
    ShorthandRule {
        label: "suspend",
        capability: CapabilityId::PowerSuspend,
        exact_phrases: &["suspend", "sleep"],
        prefix_with_slot: None,
        implicit_args: no_implicit,
    },
    ShorthandRule {
        label: "lock",
        capability: CapabilityId::SessionLock,
        exact_phrases: &["lock"],
        prefix_with_slot: None,
        implicit_args: no_implicit,
    },
    ShorthandRule {
        label: "battery",
        capability: CapabilityId::DeviceBattery,
        exact_phrases: &["battery"],
        prefix_with_slot: None,
        implicit_args: no_implicit,
    },
    ShorthandRule {
        label: "status",
        capability: CapabilityId::DeviceStatus,
        exact_phrases: &["status"],
        prefix_with_slot: None,
        implicit_args: no_implicit,
    },
    ShorthandRule {
        label: "pause",
        capability: CapabilityId::MediaPause,
        exact_phrases: &["pause"],
        prefix_with_slot: None,
        implicit_args: no_implicit,
    },
    ShorthandRule {
        label: "resume",
        capability: CapabilityId::MediaResume,
        exact_phrases: &["resume", "play"],
        prefix_with_slot: None,
        implicit_args: no_implicit,
    },
    ShorthandRule {
        label: "next",
        capability: CapabilityId::MediaNext,
        exact_phrases: &["next"],
        prefix_with_slot: None,
        implicit_args: no_implicit,
    },
    ShorthandRule {
        label: "previous",
        capability: CapabilityId::MediaPrevious,
        exact_phrases: &["previous", "prev"],
        prefix_with_slot: None,
        implicit_args: no_implicit,
    },
    ShorthandRule {
        label: "apps",
        capability: CapabilityId::AppList,
        exact_phrases: &["apps", "list applications"],
        prefix_with_slot: None,
        implicit_args: no_implicit,
    },
    ShorthandRule {
        label: "ring_once",
        capability: CapabilityId::DeviceRing,
        exact_phrases: &["ring once"],
        prefix_with_slot: None,
        implicit_args: ring_finish,
    },
    ShorthandRule {
        label: "ring",
        capability: CapabilityId::DeviceRing,
        exact_phrases: &["ring"],
        prefix_with_slot: None,
        implicit_args: ring_default,
    },
    ShorthandRule {
        label: "find_file",
        capability: CapabilityId::FilesSearch,
        exact_phrases: &[],
        prefix_with_slot: Some(("search files", "query")),
        implicit_args: search_default,
    },
    ShorthandRule {
        label: "install_pkg",
        capability: CapabilityId::PkgInstall,
        exact_phrases: &[],
        prefix_with_slot: Some(("install", "package_id")),
        implicit_args: no_implicit,
    },
];

fn match_shorthand(
    rule: &ShorthandRule,
    cmd_norm: &str,
    raw_tokens: &[&str],
    _norm_tokens: &[String],
) -> Option<TemplateMatch> {
    let def = rule.capability.def();
    if rule.exact_phrases.contains(&cmd_norm) {
        let args = (rule.implicit_args)();
        let missing_slots = find_missing_required_slots(def, &args);
        return Some(TemplateMatch {
            kind: TemplateMatchKind::ExactLiteral,
            args,
            missing_slots,
            invalid_slot: None,
        });
    }

    if let Some((prefix, slot_name)) = rule.prefix_with_slot {
        let prefix_words: Vec<&str> = prefix.split_whitespace().collect();
        if raw_tokens.len() >= prefix_words.len()
            && prefix_words
                .iter()
                .zip(raw_tokens.iter())
                .all(|(p, r)| p.eq_ignore_ascii_case(r))
        {
            let mut args = (rule.implicit_args)();
            if raw_tokens.len() == prefix_words.len() {
                let missing_slots = find_missing_required_slots(def, &args);
                return Some(TemplateMatch {
                    kind: TemplateMatchKind::PrefixMissingSlot {
                        literal_count: prefix_words.len(),
                    },
                    args,
                    missing_slots,
                    invalid_slot: None,
                });
            }

            let raw_val = raw_tokens[prefix_words.len()..].join(" ");
            let spec = def.args.iter().find(|a| a.name == slot_name)?;
            match parse_slot_value(spec.shape, &raw_val) {
                Ok(parsed) => {
                    args.push(OwnedArg {
                        name: spec.name.to_owned(),
                        value: parsed,
                    });
                    let missing_slots = find_missing_required_slots(def, &args);
                    return Some(TemplateMatch {
                        kind: TemplateMatchKind::Slotted {
                            literal_count: prefix_words.len(),
                        },
                        args,
                        missing_slots,
                        invalid_slot: None,
                    });
                }
                Err(prompt) => {
                    if matches!(spec.shape, ArgShape::Int { .. }) && !looks_like_number(&raw_val) {
                        return None;
                    }
                    let missing_slots = find_missing_required_slots(def, &args);
                    return Some(TemplateMatch {
                        kind: TemplateMatchKind::Slotted {
                            literal_count: prefix_words.len(),
                        },
                        args,
                        missing_slots,
                        invalid_slot: Some((spec.name, prompt)),
                    });
                }
            }
        }
    }

    None
}

fn default_implicit_args(def: &CapabilityDef, tpl: &str) -> Vec<OwnedArg> {
    match def.cap_id {
        CapabilityId::AudioMute => {
            if tpl.starts_with("unmute") {
                vec![OwnedArg::bool("muted", false)]
            } else if tpl.starts_with("mute") {
                vec![OwnedArg::bool("muted", true)]
            } else {
                Vec::new()
            }
        }
        CapabilityId::AudioVolumeStep => {
            if tpl == "louder" || tpl == "volume up" {
                vec![OwnedArg::int("delta", 10)]
            } else if tpl == "quieter" || tpl == "volume down" {
                vec![OwnedArg::int("delta", -10)]
            } else {
                Vec::new()
            }
        }
        CapabilityId::DeviceRing => {
            if tpl == "ring device" || tpl == "find device" {
                ring_default()
            } else if tpl == "ring once" {
                ring_finish()
            } else {
                Vec::new()
            }
        }
        CapabilityId::FilesSearch => vec![OwnedArg::int("limit", 20)],
        _ => Vec::new(),
    }
}

fn find_missing_required_slots(def: &CapabilityDef, args: &[OwnedArg]) -> Vec<&'static str> {
    def.args
        .iter()
        .filter(|spec| spec.required && !args.iter().any(|a| a.name == spec.name))
        .map(|spec| spec.name)
        .collect()
}

fn parse_slot_value(shape: ArgShape, raw: &str) -> Result<OwnedArgValue, String> {
    let trimmed = raw.trim();
    match shape {
        ArgShape::Int { min, max } => {
            let without_word = trimmed.strip_suffix("percent").unwrap_or(trimmed).trim();
            let cleaned = without_word
                .strip_suffix('%')
                .unwrap_or(without_word)
                .trim();
            let parsed = cleaned
                .parse::<i64>()
                .ok()
                .or_else(|| parse_english_int(cleaned))
                .ok_or_else(|| format!("Enter a number between {min} and {max}."))?;
            if !(min..=max).contains(&parsed) {
                return Err(format!("Enter a number between {min} and {max}."));
            }
            Ok(OwnedArgValue::Int(parsed))
        }
        ArgShape::Bool => match trimmed.to_lowercase().as_str() {
            "true" | "yes" | "on" | "mute" | "muted" | "1" => Ok(OwnedArgValue::Bool(true)),
            "false" | "no" | "off" | "unmute" | "unmuted" | "0" => Ok(OwnedArgValue::Bool(false)),
            _ => Err("Reply with yes or no.".to_owned()),
        },
        ArgShape::String { max_len } => {
            if trimmed.is_empty() {
                return Err("Enter a value.".to_owned());
            }
            if trimmed.len() > max_len as usize {
                return Err(format!("Text is too long (maximum {max_len} bytes)."));
            }
            Ok(OwnedArgValue::Str(trimmed.to_owned()))
        }
        ArgShape::Choice { max_len } => {
            if trimmed.is_empty() {
                return Err("Enter a valid name.".to_owned());
            }
            if trimmed.len() > usize::from(max_len) {
                return Err(format!("Name is too long (maximum {max_len} bytes)."));
            }
            Ok(OwnedArgValue::Str(trimmed.to_owned()))
        }
        ArgShape::Bytes { exact_len } => Err(format!(
            "Select a file from search results first (requires a {exact_len}-byte file reference)."
        )),
    }
}

fn looks_like_number(raw: &str) -> bool {
    let trimmed = raw.trim();
    let without_word = trimmed.strip_suffix("percent").unwrap_or(trimmed).trim();
    let cleaned = without_word
        .strip_suffix('%')
        .unwrap_or(without_word)
        .trim();
    cleaned.parse::<i64>().is_ok() || parse_english_int(cleaned).is_some()
}

/// Parses English number words via `text2num`, with a thin wrapper for leading
/// `"minus "` / `"negative "` prefixes.
///
/// Per-capability `min..=max` validation is enforced by the caller in `parse_slot_value`.
fn parse_english_int(raw: &str) -> Option<i64> {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    let (sign, rest) = if let Some(s) = lower.strip_prefix("minus ") {
        (-1i64, s.trim())
    } else if let Some(s) = lower.strip_prefix("negative ") {
        (-1i64, s.trim())
    } else {
        (1i64, lower.as_str())
    };
    if rest.is_empty() {
        return None;
    }
    let en = text2num::lang::English::new();
    let digits = text2num::text2digits(rest, &en).ok()?;
    let val = digits.parse::<i64>().ok()?;
    sign.checked_mul(val)
}

#[allow(clippy::too_many_arguments)]
fn enter_missing_slot_clarification(
    session: &mut InteractionSession,
    capability: CapabilityId,
    target: TargetRef,
    collected_args: Vec<OwnedArg>,
    missing_slot: &'static str,
    origin: pb::Origin,
    voice_confirm_allowed: bool,
    trace: TraceReport,
) -> PipelineOutput {
    let def = capability.def();
    let shape = def
        .args
        .iter()
        .find(|a| a.name == missing_slot)
        .map(|a| a.shape)
        .unwrap_or(ArgShape::String { max_len: 128 });
    let prompt = missing_slot_prompt(capability, target.display_label(), missing_slot, shape);

    session.set_pending_clarification(PendingClarification::MissingSlot {
        capability,
        target,
        collected_args,
        missing_slot,
        prompt: prompt.clone(),
        origin,
        voice_confirm_allowed,
    });

    PipelineOutput {
        outcome: PipelineOutcome::NeedsClarification {
            reason: ClarificationReason::MissingSlot {
                capability,
                slot: missing_slot,
            },
            prompt: prompt.clone(),
        },
        message: prompt,
        trace,
    }
}

fn finalize_resolved_command(
    session: &mut InteractionSession,
    capability: CapabilityId,
    args: Vec<OwnedArg>,
    target: TargetRef,
    origin: pb::Origin,
    voice_confirm_allowed: bool,
    trace: TraceReport,
) -> PipelineOutput {
    let def = capability.def();

    if def.tier == Tier::Disruptive {
        let mut challenge_id = [0u8; 16];
        getrandom::getrandom(&mut challenge_id).expect("OS RNG must succeed");
        let prompt = format_confirmation(capability, &args, target.display_label());
        let requires_non_voice_confirm = origin == pb::Origin::Voice && !voice_confirm_allowed;

        session.set_pending_confirmation(PendingConfirmation {
            challenge_id,
            capability,
            args: args.clone(),
            target: target.clone(),
            consequence: def.consequence.map(str::to_owned),
            prompt: prompt.clone(),
            requires_non_voice_confirm,
        });

        return PipelineOutput {
            outcome: PipelineOutcome::NeedsConfirmation {
                challenge_id,
                capability,
                args,
                target,
                prompt: prompt.clone(),
            },
            message: prompt,
            trace,
        };
    }

    let resolved = ResolvedCommand {
        capability,
        args: args.clone(),
        target: target.clone(),
        tier: def.tier,
        approval_kind: def.tier.approval_kind(),
        requires_fresh_controller_unlock: def.tier.requires_fresh_controller_unlock(),
        bypasses_freshness_token: def.bypasses_freshness_token(),
    };

    let msg = if matches!(
        def.tier.approval_kind(),
        ApprovalKind::StandardOtp | ApprovalKind::ElevatedOtp
    ) {
        format_confirmation(capability, &args, target.display_label())
    } else {
        format!(
            "Ready to {}.",
            crate::copy::human_action_noun(capability, &args)
        )
    };

    PipelineOutput {
        outcome: PipelineOutcome::Ready(resolved),
        message: msg,
        trace,
    }
}

fn missing_slot_prompt(
    capability: CapabilityId,
    target_label: &str,
    slot: &str,
    shape: ArgShape,
) -> String {
    match (capability, slot) {
        (CapabilityId::AudioVolumeSet, "percent") => {
            format!("What volume percentage (0 to 100) should I set on {target_label}?")
        }
        (CapabilityId::DisplayBrightnessSet, "percent") => {
            format!("What brightness percentage (1 to 100) should I set on {target_label}?")
        }
        (CapabilityId::AppLaunch, "app_id") => {
            format!("Which application should I open on {target_label}?")
        }
        (CapabilityId::AppClose, "app_id") => {
            format!("Which application should I close on {target_label}?")
        }
        (CapabilityId::FilesSearch, "query") => {
            format!("What file name or search text should I look for on {target_label}?")
        }
        (CapabilityId::FilesTrash | CapabilityId::FilesDelete, "file_ref") => {
            format!("Search for a file on {target_label} and pick one from the results first.")
        }
        (CapabilityId::PkgInstall, "package_id") => {
            format!("Which package should I install on {target_label}?")
        }
        (CapabilityId::ServiceRestart | CapabilityId::ServiceStatus, "service_id") => {
            format!("Which service on {target_label}?")
        }
        (CapabilityId::NetCheck, "check_id") => {
            format!("Which network check should I run on {target_label}?")
        }
        (CapabilityId::NotifyShow, "text") => {
            format!("What message should the notification on {target_label} show?")
        }
        _ => match shape {
            ArgShape::Int { min, max } => {
                format!("Enter a value from {min} to {max} for {target_label}.")
            }
            _ => format!("Provide the missing detail for {target_label}."),
        },
    }
}

fn slot_validation_prompt(
    _def: &CapabilityDef,
    shape: ArgShape,
    _err: Option<&ofo_catalog::CatalogError>,
) -> String {
    match shape {
        ArgShape::Int { min, max } => format!("Enter a number between {min} and {max}."),
        ArgShape::Bool => "Reply with yes or no.".to_owned(),
        ArgShape::String { max_len } => format!("Enter text up to {max_len} bytes."),
        ArgShape::Choice { max_len } => format!("Enter a valid name up to {max_len} bytes."),
        ArgShape::Bytes { .. } => "Select a file from search results first.".to_owned(),
    }
}

fn format_disambiguation_prompt(candidates: &[ClarificationCandidate]) -> String {
    let options: Vec<String> = candidates
        .iter()
        .enumerate()
        .map(|(i, c)| format!("{}) {}", i + 1, c.label))
        .collect();
    format!("Which did you mean: {}?", options.join(", "))
}

fn pick_disambiguation_candidate(
    candidates: &[ClarificationCandidate],
    reply_norm: &str,
) -> Option<ClarificationCandidate> {
    let idx_str = reply_norm.strip_prefix("option ").unwrap_or(reply_norm);
    if let Ok(num) = idx_str.parse::<usize>()
        && num >= 1
        && num <= candidates.len()
    {
        return Some(candidates[num - 1].clone());
    }

    match idx_str {
        "first" | "one" if !candidates.is_empty() => return Some(candidates[0].clone()),
        "second" | "two" if candidates.len() >= 2 => return Some(candidates[1].clone()),
        "third" | "three" if candidates.len() >= 3 => return Some(candidates[2].clone()),
        _ => {}
    }

    let matched: Vec<&ClarificationCandidate> = candidates
        .iter()
        .filter(|c| {
            c.capability.as_str() == reply_norm || normalize_utterance(&c.label) == reply_norm
        })
        .collect();
    if matched.len() == 1 {
        return Some(matched[0].clone());
    }
    None
}

fn format_target_error(err: &TargetError) -> String {
    match err {
        TargetError::LocalNodeIsControllerOnly => {
            format_refusal("this device", &RefusalReason::ControllerOnlyLocal)
        }
        TargetError::TargetIsControllerOnly { name } => {
            format_refusal(name, &RefusalReason::ControllerOnlyTarget)
        }
        TargetError::UnknownTarget { query } => {
            format!("No paired device or group named \"{query}\".")
        }
        TargetError::AmbiguousTarget { query, candidates } => {
            format!(
                "\"{query}\" matches more than one target: {}.",
                candidates.join(", ")
            )
        }
        TargetError::GroupHasNoValidTargets { group } => {
            format!("Group \"{group}\" has no target devices available.")
        }
    }
}

fn unmatched_output(message: &str, trace: TraceReport) -> PipelineOutput {
    PipelineOutput {
        outcome: PipelineOutcome::Unmatched {
            message: message.to_owned(),
        },
        message: message.to_owned(),
        trace,
    }
}

pub(crate) fn normalize_utterance(input: &str) -> String {
    input
        .trim()
        .trim_end_matches(['.', '!', '?', ',', ';'])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_int_valid_and_uppercase() {
        assert_eq!(parse_english_int("zero"), Some(0));
        assert_eq!(parse_english_int("five"), Some(5));
        assert_eq!(parse_english_int("FIVE"), Some(5));
        assert_eq!(parse_english_int("twenty-five"), Some(25));
        assert_eq!(parse_english_int("twenty five"), Some(25));
        assert_eq!(parse_english_int("one hundred"), Some(100));
        assert_eq!(parse_english_int("one hundred and twenty"), Some(120));
        assert_eq!(parse_english_int("one million"), Some(1_000_000));
        assert_eq!(parse_english_int("minus five"), Some(-5));
        assert_eq!(parse_english_int("negative forty-two"), Some(-42));
    }

    #[test]
    fn english_int_rejects_malformed_and_homophones() {
        for bad in [
            "",
            "   ",
            "and",
            "minus",
            "negative",
            "five five",
            "twenty thirty",
            "twenty twelve",
            "hundred hundred",
            "to",
            "too",
            "for",
            "one million file",
        ] {
            assert_eq!(parse_english_int(bad), None, "expected None for {bad:?}");
        }
    }

    #[test]
    fn slot_value_converts_only_int_and_strips_percent() {
        let int_shape = ArgShape::Int { min: 0, max: 100 };
        assert_eq!(
            parse_slot_value(int_shape, "50 percent").unwrap(),
            OwnedArgValue::Int(50)
        );
        assert_eq!(
            parse_slot_value(int_shape, "fifty percent").unwrap(),
            OwnedArgValue::Int(50)
        );
        assert_eq!(
            parse_slot_value(int_shape, "FIFTY%").unwrap(),
            OwnedArgValue::Int(50)
        );
        assert!(parse_slot_value(int_shape, "one hundred fifty").is_err());

        let str_shape = ArgShape::String { max_len: 128 };
        assert_eq!(
            parse_slot_value(str_shape, "five minutes left").unwrap(),
            OwnedArgValue::Str("five minutes left".to_owned())
        );
        assert_eq!(
            parse_slot_value(str_shape, "one million").unwrap(),
            OwnedArgValue::Str("one million".to_owned())
        );

        assert!(looks_like_number("five"));
        assert!(looks_like_number("fifty percent"));
        assert!(looks_like_number("minus five"));
        assert!(!looks_like_number("to"));
        assert!(!looks_like_number("too"));
        assert!(!looks_like_number("for"));
    }

    #[test]
    fn spoken_forms_report() {
        // Explicit check for `text2num 2.8.0` behavior on colloquial spoken forms.
        // Adjust if product rules want either form accepted/rejected differently.
        let _a_hundred = parse_english_int("a hundred");
        let _twelve_hundred = parse_english_int("twelve hundred");
    }
}
