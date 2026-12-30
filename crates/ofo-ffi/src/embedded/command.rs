//! Controller command submission, confirmation/OTP handling, cancel, Tier 9 Kill, and local Halt.

use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Result, anyhow, bail};
use ofo_catalog::{CapabilityId, Tier};
use ofo_controller::{PipelineInput, PipelineOutcome, ResolvedCommand, TargetRef, UiSurfaceId};
use ofo_proto::{PROTOCOL_VERSION, pb};
use zeroize::Zeroize;

use crate::api::CommandOutcomeDto;
use crate::embedded::EmbeddedNode;
use crate::embedded::util::{cancelled_outcome, peer_label_or_short, unlock_required_message};

pub(crate) fn resolved_from(
    capability: CapabilityId,
    args: Vec<ofo_controller::OwnedArg>,
    target: TargetRef,
) -> ResolvedCommand {
    let def = capability.def();
    ResolvedCommand {
        capability,
        args,
        target,
        tier: def.tier,
        approval_kind: def.tier.approval_kind(),
        requires_fresh_controller_unlock: def.tier.requires_fresh_controller_unlock(),
        bypasses_freshness_token: def.tier.bypasses_freshness_token(),
    }
}

fn status_str(status: pb::Status) -> &'static str {
    match status {
        pb::Status::Unspecified => "failed",
        pb::Status::Ok => "ok",
        pb::Status::Failed => "failed",
        pb::Status::Denied => "denied",
        pb::Status::Cancelled => "cancelled",
        pb::Status::TimedOut => "timed_out",
        pb::Status::Killed => "killed",
        pb::Status::KillPendingNonInterruptible => "kill_pending",
    }
}

fn error_code_str(code: pb::ErrorCode) -> &'static str {
    match code {
        pb::ErrorCode::Unspecified => "failed",
        pb::ErrorCode::UnsupportedVersion => "unsupported_version",
        pb::ErrorCode::UnknownCapability => "unknown_capability",
        pb::ErrorCode::InvalidArgs => "invalid_args",
        pb::ErrorCode::Denied => "denied",
        pb::ErrorCode::StaleToken => "stale_token",
        pb::ErrorCode::Busy => "busy",
        pb::ErrorCode::ChallengeExpired => "challenge_expired",
        pb::ErrorCode::BadOtp => "bad_otp",
        pb::ErrorCode::LockedOut => "locked_out",
        pb::ErrorCode::Killed => "killed",
        pb::ErrorCode::NeedsUnlock => "needs_unlock",
    }
}

fn empty_outcome(surface_id: &str, status: &str, message: impl Into<String>) -> CommandOutcomeDto {
    CommandOutcomeDto {
        status: status.to_owned(),
        message: message.into(),
        surface_id: surface_id.to_owned(),
        request_id: None,
        capability: None,
        target_label: None,
        tier: None,
        challenge_id: None,
        challenge_kind: None,
        prompt: None,
        fresh_unlock_required: false,
        otp_required: false,
        dispatch_attempted: false,
        result_status: None,
        pending_request_ids: Vec::new(),
        error_code: None,
    }
}

pub(crate) fn frames_to_outcome(surface_id: &str, frames: &[pb::Frame]) -> CommandOutcomeDto {
    if frames.is_empty() {
        return empty_outcome(surface_id, "failed", "No response from Target.");
    }

    // Confirmation/OTP requests take priority (even in a batch).
    for frame in frames {
        if let Some(pb::frame::Body::ConfirmationRequest(req)) = &frame.body {
            let challenge_id = hex::encode(&req.challenge_id);
            let kind =
                pb::ChallengeKind::try_from(req.kind).unwrap_or(pb::ChallengeKind::Unspecified);
            let mut out = empty_outcome(surface_id, "confirmation_required", "");
            out.challenge_id = Some(challenge_id);
            out.request_id = Some(hex::encode(&req.request_id));
            match kind {
                pb::ChallengeKind::Confirm => {
                    out.challenge_kind = Some("confirm".into());
                    out.tier = Some(2);
                    out.message = "Confirm this action on the Target.".into();
                    out.prompt = Some("Approve this action?".into());
                }
                pb::ChallengeKind::OtpStandard => {
                    out.status = "otp_required".into();
                    out.challenge_kind = Some("otp_standard".into());
                    out.tier = Some(3);
                    out.otp_required = true;
                    out.message =
                        "Enter your Standard authenticator code to run this action.".into();
                    out.prompt = Some(out.message.clone());
                }
                pb::ChallengeKind::OtpElevated => {
                    out.status = "refused".into();
                    out.challenge_kind = Some("otp_elevated".into());
                    out.tier = Some(4);
                    out.message =
                        "Privileged Tier 4 actions require the Elevated runner and cannot be completed here."
                            .into();
                    out.prompt = Some(out.message.clone());
                    out.error_code = Some("elevated_runner_required".into());
                }
                pb::ChallengeKind::Unspecified => {
                    out.challenge_kind = Some("confirm".into());
                    out.message = "Confirmation required.".into();
                }
            }
            return out;
        }
    }

    for frame in frames {
        if let Some(pb::frame::Body::Error(err)) = &frame.body {
            let code = pb::ErrorCode::try_from(err.code).unwrap_or(pb::ErrorCode::Unspecified);
            let code_label = error_code_str(code);
            let mut out = empty_outcome(surface_id, code_label, err.message.clone());
            out.request_id = Some(hex::encode(&err.request_id));
            out.error_code = Some(code_label.to_owned());
            return out;
        }
    }

    let mut first_non_ok: Option<CommandOutcomeDto> = None;
    let mut pending_ids: Vec<String> = Vec::new();
    let mut first_req_id: Option<String> = None;
    let mut saw_kill_pending = false;
    for frame in frames {
        if let Some(pb::frame::Body::Result(res)) = &frame.body {
            if first_req_id.is_none() {
                first_req_id = Some(hex::encode(&res.request_id));
            }
            for id in &res.pending_request_ids {
                pending_ids.push(hex::encode(id));
            }
            let status = pb::Status::try_from(res.status).unwrap_or(pb::Status::Unspecified);
            match status {
                pb::Status::Ok => {}
                pb::Status::KillPendingNonInterruptible => saw_kill_pending = true,
                pb::Status::Cancelled => {
                    if first_non_ok.is_none() {
                        let mut out = empty_outcome(surface_id, "cancelled", "Cancelled.");
                        out.result_status = Some("cancelled".into());
                        out.request_id = Some(hex::encode(&res.request_id));
                        first_non_ok = Some(out);
                    }
                }
                pb::Status::Killed => {
                    if first_non_ok.is_none() {
                        let mut out =
                            empty_outcome(surface_id, "killed", "Remote control stopped.");
                        out.result_status = Some("killed".into());
                        out.request_id = Some(hex::encode(&res.request_id));
                        first_non_ok = Some(out);
                    }
                }
                other => {
                    if first_non_ok.is_none() {
                        let s = status_str(other);
                        let msg = match other {
                            pb::Status::Denied => "Refused by the Target.",
                            pb::Status::TimedOut => "The action timed out.",
                            pb::Status::Failed => "The action did not complete.",
                            _ => "The action did not complete.",
                        };
                        let mut out = empty_outcome(surface_id, s, msg);
                        out.result_status = Some(s.into());
                        out.request_id = Some(hex::encode(&res.request_id));
                        first_non_ok = Some(out);
                    }
                }
            }
        }
    }

    if let Some(mut out) = first_non_ok {
        out.pending_request_ids = pending_ids;
        return out;
    }

    let mut out = empty_outcome(surface_id, "ok", "Done.");
    out.request_id = first_req_id;
    out.pending_request_ids = pending_ids;
    if saw_kill_pending {
        out.result_status = Some("kill_pending_non_interruptible".into());
        out.message =
            "Remote control stopped. A package install is finishing in the background.".into();
    } else {
        out.result_status = Some("ok".into());
    }
    out
}

impl EmbeddedNode {
    pub async fn submit_command_text(
        &self,
        surface_id: &str,
        text: &str,
    ) -> Result<CommandOutcomeDto> {
        self.check_controller_role()?;
        let surface = UiSurfaceId::custom(surface_id);
        let directory = self.build_directory();
        let output = {
            let mut sessions = self
                .sessions
                .lock()
                .map_err(|_| anyhow!("Session manager mutex poisoned."))?;
            self.intent_pipeline.evaluate(
                &surface,
                &mut sessions,
                &directory,
                &PipelineInput::from_text(text),
            )
        };

        match output.outcome {
            PipelineOutcome::Ready(mut resolved) => {
                resolved.target =
                    self.apply_active_target(Some(text), resolved.target, resolved.capability);
                self.dispatch_resolved(surface_id, &resolved, pb::Origin::Text)
                    .await
            }
            PipelineOutcome::NeedsConfirmation {
                challenge_id,
                capability,
                target,
                prompt,
                ..
            } => {
                let target = self.apply_active_target(Some(text), target, capability);
                self.surface_by_challenge
                    .lock()
                    .map_err(|_| anyhow!("Challenge map mutex poisoned."))?
                    .insert(challenge_id, surface_id.to_owned());
                let mut out = empty_outcome(surface_id, "confirmation_required", prompt.clone());
                out.capability = Some(capability.as_str().to_owned());
                out.target_label = Some(target.display_label().to_owned());
                out.tier = Some(u32::from(capability.def().tier.as_u8()));
                out.challenge_id = Some(hex::encode(challenge_id));
                out.challenge_kind = Some("confirm".into());
                out.prompt = Some(prompt);
                Ok(out)
            }
            PipelineOutcome::ConfirmationDecision {
                challenge_id,
                approved,
                capability,
                args,
                target,
            } => {
                if let Ok(mut m) = self.surface_by_challenge.lock() {
                    m.remove(&challenge_id);
                }
                let target = self.apply_active_target(Some(text), target, capability);
                if !approved {
                    return Ok(cancelled_outcome(surface_id, target.display_label()));
                }
                let resolved = resolved_from(capability, args, target);
                self.dispatch_resolved(surface_id, &resolved, pb::Origin::Text)
                    .await
            }
            PipelineOutcome::NeedsClarification { reason, prompt } => {
                let mut out = empty_outcome(surface_id, "clarification_required", prompt.clone());
                out.challenge_kind = Some(format!("{reason:?}"));
                out.prompt = Some(prompt);
                Ok(out)
            }
            PipelineOutcome::Cancel { .. } => {
                self.cancel_surface(surface_id).await;
                let mut out = empty_outcome(surface_id, "cancelled", "Cancelled.");
                out.result_status = Some("cancelled".into());
                Ok(out)
            }
            PipelineOutcome::Refused { reason, message } => {
                let mut out = empty_outcome(surface_id, "refused", message);
                out.error_code = Some(format!("{reason:?}"));
                Ok(out)
            }
            PipelineOutcome::TargetError(_) => {
                Ok(empty_outcome(surface_id, "target_error", output.message))
            }
            PipelineOutcome::Unmatched { message } => {
                Ok(empty_outcome(surface_id, "unmatched", message))
            }
        }
    }

    /// Redirects an implicit self-target command to the persisted `active_target` unless
    /// the command is `control.kill` or the user explicitly addressed this device.
    pub(crate) fn apply_active_target(
        &self,
        text: Option<&str>,
        mut target: TargetRef,
        cap: CapabilityId,
    ) -> TargetRef {
        if cap == CapabilityId::ControlKill {
            return target;
        }
        if let Some(raw) = text {
            let lower = raw.trim().to_ascii_lowercase();
            if lower.contains("this device")
                || lower.contains("my device")
                || lower.contains("myself")
                || lower.contains("self")
                || lower.contains("local")
            {
                return target;
            }
        }
        let self_id = self.self_id();
        let is_self_target = matches!(&target, TargetRef::Node(n) if n.node_id == self_id);
        if is_self_target
            && let Some(active_id) = self
                .node
                .controller_db()
                .and_then(|db| db.active_target().ok())
                .flatten()
            && active_id != self_id
            && let Some(peer) = self.find_controller_peer(&active_id)
        {
            let label = libofo_node::format_peer_label(&peer.name, &peer.display_id);
            target = TargetRef::Node(ofo_controller::ResolvedNode {
                node_id: active_id,
                display_name: label,
                is_self: false,
            });
        }
        target
    }

    pub(crate) async fn dispatch_resolved(
        &self,
        surface_id: &str,
        resolved: &ResolvedCommand,
        origin: pb::Origin,
    ) -> Result<CommandOutcomeDto> {
        let self_id = self.self_id();
        let is_local_target = match &resolved.target {
            TargetRef::Node(node) => node.node_id == self_id,
            TargetRef::Group { .. } => false,
        };
        let is_local_halt = resolved.capability == CapabilityId::ControlKill && is_local_target;
        if resolved.requires_fresh_controller_unlock && !is_local_halt && self.needs_unlock() {
            let msg = unlock_required_message(resolved);
            let mut out = empty_outcome(surface_id, "needs_unlock", msg.clone());
            out.capability = Some(resolved.capability.as_str().to_owned());
            out.target_label = Some(resolved.target.display_label().to_owned());
            out.tier = Some(u32::from(resolved.tier.as_u8()));
            out.prompt = Some(format!(
                "{msg} Fresh local unlock is required.{}",
                if matches!(resolved.tier, Tier::Destructive | Tier::Privileged) {
                    " An authenticator code is requested after unlock."
                } else {
                    ""
                }
            ));
            out.fresh_unlock_required = true;
            out.otp_required = matches!(resolved.tier, Tier::Destructive | Tier::Privileged);
            return Ok(out);
        }
        if is_local_halt {
            let mut outcome = self.trigger_local_halt_core();
            outcome.surface_id = surface_id.to_owned();
            return Ok(outcome);
        }

        let targets: Vec<Vec<u8>> = match &resolved.target {
            TargetRef::Node(node) => vec![node.node_id.to_vec()],
            TargetRef::Group { members, .. } => {
                members.iter().map(|m| m.node_id.to_vec()).collect()
            }
        };
        if targets.is_empty() {
            bail!("No Target matched that request.");
        }
        let batch_id = if targets.len() > 1 {
            let mut bid = [0u8; 16];
            getrandom::getrandom(&mut bid).map_err(|e| anyhow!("CSPRNG failed: {e}"))?;
            Some(bid.to_vec())
        } else {
            None
        };
        let issued_at_unix_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
            .unwrap_or(0);
        let args = resolved.to_proto_args();
        let mut frames = Vec::new();
        let mut first_request_id = Vec::new();
        let target_count = targets.len();
        for target_node in targets {
            let mut req_id = [0u8; 16];
            getrandom::getrandom(&mut req_id).map_err(|e| anyhow!("CSPRNG failed: {e}"))?;
            if first_request_id.is_empty() {
                first_request_id = req_id.to_vec();
            }
            // Local self-commands take the full Target path, including freshness-token validation
            // (except control.kill which is exempt).
            let freshness_token = if target_node.as_slice() == self_id.as_slice()
                && resolved.capability != CapabilityId::ControlKill
            {
                match self
                    .runtime
                    .command_handler()
                    .issue_freshness_token(self.local_ctx())
                    .await
                {
                    Ok(tok) => tok.to_vec(),
                    Err(err) => {
                        let mut out = empty_outcome(
                            surface_id,
                            "failed",
                            format!("Failed to prepare request: {err}"),
                        );
                        out.capability = Some(resolved.capability.as_str().to_owned());
                        out.target_label = Some(resolved.target.display_label().to_owned());
                        out.tier = Some(u32::from(resolved.tier.as_u8()));
                        return Ok(out);
                    }
                }
            } else {
                Vec::new()
            };
            let cmd = pb::Command {
                meta: Some(pb::RequestMeta {
                    id: req_id.to_vec(),
                    protocol_version: u32::from(PROTOCOL_VERSION),
                    target_node,
                    freshness_token,
                    user_id: String::new(),
                    auth_method: pb::AuthMethod::DeviceUnlock as i32,
                    origin: origin as i32,
                    issued_at_unix_ms,
                    dry_run: false,
                }),
                capability: resolved.capability.as_str().to_owned(),
                args: args.clone(),
                batch_id: batch_id.clone(),
            };
            self.record_active_request(&hex::encode(req_id), surface_id);
            let response_frames = self
                .runtime
                .command_handler()
                .handle_command(self.local_ctx(), cmd)
                .await;
            frames.extend(response_frames);
        }
        let mut outcome = frames_to_outcome(surface_id, &frames);
        outcome.request_id = Some(hex::encode(&first_request_id));
        outcome.capability = Some(resolved.capability.as_str().to_owned());
        outcome.target_label = Some(resolved.target.display_label().to_owned());
        outcome.tier = Some(u32::from(resolved.tier.as_u8()));
        outcome.dispatch_attempted = true;

        if outcome.status == "ok" && outcome.result_status.as_deref() == Some("ok") {
            let done = ofo_controller::human_action_done(resolved.capability, &resolved.args);
            outcome.message = if target_count > 1 {
                format!("Done: {done} ({target_count} Targets).")
            } else {
                format!("Done: {done}.")
            };
        }

        if let Some(challenge_hex) = &outcome.challenge_id
            && let Ok(bytes) = hex::decode(challenge_hex)
            && let Ok(id) = <[u8; 16]>::try_from(bytes.as_slice())
        {
            self.register_controller_challenge(id, surface_id);
        }

        Ok(outcome)
    }

    pub async fn reply_confirmation(
        &self,
        challenge_id: &str,
        approved: bool,
    ) -> Result<CommandOutcomeDto> {
        self.reply_confirmation_with_channel(challenge_id, approved, false, false, false)
            .await
    }

    pub async fn reply_confirmation_voice(
        &self,
        challenge_id: &str,
        approved: bool,
        wake_word_triggered: bool,
        push_to_talk: bool,
    ) -> Result<CommandOutcomeDto> {
        self.reply_confirmation_with_channel(
            challenge_id,
            approved,
            true,
            wake_word_triggered,
            push_to_talk,
        )
        .await
    }

    async fn reply_confirmation_with_channel(
        &self,
        challenge_id: &str,
        approved: bool,
        via_voice: bool,
        wake_word_triggered: bool,
        push_to_talk: bool,
    ) -> Result<CommandOutcomeDto> {
        if via_voice && approved {
            let enrolled = self.voice_enrolled.load(Ordering::SeqCst);
            if (wake_word_triggered || !enrolled) && !push_to_talk {
                let mut out = empty_outcome(
                    "",
                    "refused",
                    if wake_word_triggered {
                        "Tap or type to confirm a command started by the wake word."
                    } else {
                        "Tap, type, or hold push-to-talk to confirm; hands-free voice confirmation is unavailable."
                    },
                );
                out.tier = Some(u32::from(Tier::Disruptive.as_u8()));
                out.challenge_id = Some(challenge_id.to_owned());
                out.challenge_kind = Some("confirm".into());
                out.error_code = Some("non_voice_confirm_required".into());
                return Ok(out);
            }
        }

        let raw = hex::decode(challenge_id.trim())
            .map_err(|_| anyhow!("Invalid confirmation challenge id."))?;
        let id: [u8; 16] = raw
            .as_slice()
            .try_into()
            .map_err(|_| anyhow!("Confirmation challenge id must be 16 bytes."))?;

        // Target-side challenge (local Target engine or remote peer).
        let pending_target = self
            .pending_challenges
            .lock()
            .map_err(|_| anyhow!("Pending challenges mutex poisoned."))?
            .get(&id)
            .cloned();
        if let Some(pending) = pending_target {
            if approved && pending.kind != pb::ChallengeKind::Confirm {
                let surface_id = self
                    .surface_by_challenge
                    .lock()
                    .ok()
                    .and_then(|m| m.get(&id).cloned())
                    .unwrap_or_default();
                let (kind, msg) = match pending.kind {
                    pb::ChallengeKind::OtpStandard => (
                        "otp_standard",
                        "Enter your Standard authenticator code to continue.",
                    ),
                    pb::ChallengeKind::OtpElevated => (
                        "otp_elevated",
                        "This privileged action requires the Elevated runner and cannot be confirmed here.",
                    ),
                    _ => ("confirm", "Confirmation required."),
                };
                let mut out = empty_outcome(surface_id.as_str(), "otp_required", msg);
                out.challenge_id = Some(challenge_id.to_owned());
                out.challenge_kind = Some(kind.into());
                out.prompt = Some(msg.into());
                out.otp_required = pending.kind == pb::ChallengeKind::OtpStandard;
                return Ok(out);
            }
            let reply = pb::ConfirmationReply {
                challenge_id: id.to_vec(),
                approved,
                otp: None,
            };
            let frames = self
                .runtime
                .command_handler()
                .handle_confirmation_reply(self.local_ctx(), reply)
                .await;
            let surface = self
                .surface_by_challenge
                .lock()
                .ok()
                .and_then(|mut m| m.remove(&id))
                .unwrap_or_default();
            let mut out = frames_to_outcome(&surface, &frames);
            out.dispatch_attempted = true;
            return Ok(out);
        }

        // Controller-side Tier 2 pending confirmation scoped to a surface.
        let surface = self
            .surface_by_challenge
            .lock()
            .map_err(|_| anyhow!("Challenge map mutex poisoned."))?
            .remove(&id);
        let Some(surface) = surface else {
            bail!("No pending confirmation matches that challenge.");
        };
        let ui_surface = UiSurfaceId::custom(surface.clone());
        let directory = self.build_directory();
        let word = if approved { "yes" } else { "no" };
        let input = if via_voice {
            let enrolled = self.voice_enrolled.load(Ordering::SeqCst);
            let allowed = push_to_talk || (enrolled && !wake_word_triggered);
            PipelineInput::from_hypotheses(vec![word.to_owned()])
                .with_voice_confirm_allowed(allowed)
        } else {
            PipelineInput::from_text(word)
        };
        let output = {
            let mut sessions = self
                .sessions
                .lock()
                .map_err(|_| anyhow!("Session manager mutex poisoned."))?;
            self.intent_pipeline
                .evaluate(&ui_surface, &mut sessions, &directory, &input)
        };
        match output.outcome {
            PipelineOutcome::ConfirmationDecision {
                approved: decision_approved,
                capability,
                args,
                target,
                ..
            } => {
                let target = self.apply_active_target(None, target, capability);
                if !decision_approved {
                    return Ok(cancelled_outcome(&surface, target.display_label()));
                }
                let resolved = resolved_from(capability, args, target);
                self.dispatch_resolved(&surface, &resolved, pb::Origin::Text)
                    .await
            }
            _ => {
                let mut out = empty_outcome(&surface, "refused", output.message);
                out.challenge_id = Some(challenge_id.to_owned());
                out.challenge_kind = Some("confirm".into());
                Ok(out)
            }
        }
    }

    pub async fn submit_otp(
        &self,
        challenge_id: &str,
        code_bytes: Vec<u8>,
    ) -> Result<CommandOutcomeDto> {
        let mut code = zeroize::Zeroizing::new(code_bytes);
        let raw = hex::decode(challenge_id.trim())
            .map_err(|_| anyhow!("Invalid confirmation challenge id."))?;
        let id: [u8; 16] = raw
            .as_slice()
            .try_into()
            .map_err(|_| anyhow!("Confirmation challenge id must be 16 bytes."))?;

        let pending = self
            .pending_challenges
            .lock()
            .map_err(|_| anyhow!("Pending challenges mutex poisoned."))?
            .get(&id)
            .cloned();
        let Some(pending) = pending else {
            bail!("No pending authenticator challenge matches that id.");
        };
        match pending.kind {
            pb::ChallengeKind::OtpStandard => {}
            pb::ChallengeKind::OtpElevated => {
                let mut out = empty_outcome(
                    "",
                    "refused",
                    "Privileged Tier 4 actions require the Elevated runner; this node never accepts Tier 4 OTP codes.",
                );
                out.tier = Some(4);
                out.challenge_id = Some(challenge_id.to_owned());
                out.challenge_kind = Some("otp_elevated".into());
                out.error_code = Some("elevated_runner_required".into());
                return Ok(out);
            }
            _ => bail!("This confirmation does not use an authenticator code."),
        }
        let code_str = std::str::from_utf8(&code)
            .map_err(|_| anyhow!("Authenticator code must be UTF-8 digits."))?
            .to_owned();
        let reply = pb::ConfirmationReply {
            challenge_id: id.to_vec(),
            approved: true,
            otp: Some(code_str),
        };
        let frames = self
            .runtime
            .command_handler()
            .handle_confirmation_reply(self.local_ctx(), reply)
            .await;
        code.zeroize();
        let surface = self
            .surface_by_challenge
            .lock()
            .ok()
            .and_then(|m| m.get(&id).cloned())
            .unwrap_or_default();
        let mut outcome = frames_to_outcome(&surface, &frames);
        let retryable_bad_otp = outcome.status == "bad_otp";
        if !retryable_bad_otp && let Ok(mut m) = self.surface_by_challenge.lock() {
            m.remove(&id);
        }
        outcome.challenge_id = Some(challenge_id.to_owned());
        outcome.challenge_kind = Some("otp_standard".into());
        outcome.otp_required = retryable_bad_otp;
        Ok(outcome)
    }

    pub async fn cancel_active(&self, request_id: &str) -> Result<CommandOutcomeDto> {
        let trimmed = request_id.trim();
        let surface = if trimmed.is_empty() {
            None
        } else {
            self.active_requests
                .lock()
                .ok()
                .and_then(|mut map| map.remove(trimmed))
                .map(|e| e.surface_id)
        };
        if let Some(surface_id) = surface.as_deref()
            && let Ok(mut sessions) = self.sessions.lock()
            && let Some(session) = sessions.get(&UiSurfaceId::custom(surface_id))
        {
            let pending = session.pending_confirmation().map(|p| p.challenge_id);
            if let Some(id) = pending
                && let Ok(mut m) = self.surface_by_challenge.lock()
            {
                m.remove(&id);
            }
            sessions.clear_surface(&UiSurfaceId::custom(surface_id));
        }
        if trimmed.is_empty()
            && let Ok(mut map) = self.surface_by_challenge.lock()
        {
            let ids: Vec<[u8; 16]> = map.keys().copied().collect();
            for id in ids {
                if let Ok(mut sessions) = self.sessions.lock()
                    && let Some(surface) = map.get(&id)
                {
                    sessions.clear_surface(&UiSurfaceId::custom(surface));
                }
            }
            map.clear();
        }
        let req_bytes = if trimmed.is_empty() {
            Vec::new()
        } else {
            hex::decode(trimmed).map_err(|_| anyhow!("requestId must be a hex string."))?
        };
        let cancel = pb::Cancel {
            what: Some(pb::cancel::What::RequestId(req_bytes)),
        };
        let frames = self
            .runtime
            .command_handler()
            .handle_cancel(self.local_ctx(), cancel)
            .await;
        let mut out = frames_to_outcome(surface.as_deref().unwrap_or(""), &frames);
        if out.status != "denied" && out.error_code.is_none() {
            out.status = "cancelled".into();
            out.message = "Cancelled.".into();
        }
        Ok(out)
    }

    /// Drops the confirmation and stops the requests belonging to one UI surface only.
    pub(crate) async fn cancel_surface(&self, surface_id: &str) {
        let mut challenges: Vec<[u8; 16]> = Vec::new();
        if let Ok(mut map) = self.surface_by_challenge.lock() {
            map.retain(|id, surface| {
                let other = surface.as_str() != surface_id;
                if !other {
                    challenges.push(*id);
                }
                other
            });
        }
        if let Ok(mut pending) = self.pending_challenges.lock() {
            for id in &challenges {
                pending.remove(id);
            }
        }
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.clear_surface(&UiSurfaceId::custom(surface_id));
        }
        let requests: Vec<String> = match self.active_requests.lock() {
            Ok(mut map) => {
                let ids: Vec<String> = map
                    .iter()
                    .filter(|(_, r)| r.surface_id == surface_id)
                    .map(|(id, _)| id.clone())
                    .collect();
                for id in &ids {
                    map.remove(id);
                }
                ids
            }
            Err(_) => Vec::new(),
        };
        for id in requests {
            let Ok(bytes) = hex::decode(&id) else {
                continue;
            };
            let cancel = pb::Cancel {
                what: Some(pb::cancel::What::RequestId(bytes)),
            };
            let _ = self
                .runtime
                .command_handler()
                .handle_cancel(self.local_ctx(), cancel)
                .await;
        }
    }

    pub async fn trigger_kill(&self, target_node_id: &str) -> Result<CommandOutcomeDto> {
        self.check_controller_role()?;
        let self_id = self.self_id();
        let self_hex = hex::encode(self_id);
        let self_display = self.node.identity().display_id().to_owned();
        let trimmed = target_node_id.trim();
        let is_self = trimmed == self_display
            || trimmed.eq_ignore_ascii_case(&self_hex)
            || matches!(trimmed, "self" | "local" | "this device");

        if trimmed.is_empty() || is_self {
            if is_self {
                let mut out = self.trigger_local_halt_core();
                out.surface_id = String::new();
                return Ok(out);
            }
            let active_id = self
                .node
                .controller_db()
                .and_then(|db| db.active_target().ok())
                .flatten();
            let Some(peer) = active_id.and_then(|id| self.find_controller_peer(&id)) else {
                bail!("No active Target is selected.");
            };
            return self
                .trigger_kill_remote(peer.node_id, &peer.name, &peer.display_id)
                .await;
        }

        let Some(peer) = self.find_controller_peer_by_ident(trimmed) else {
            bail!("No paired Target matches `{trimmed}`.");
        };
        self.trigger_kill_remote(peer.node_id, &peer.name, &peer.display_id)
            .await
    }

    async fn trigger_kill_remote(
        &self,
        node_id: [u8; 32],
        name: &str,
        display_id: &str,
    ) -> Result<CommandOutcomeDto> {
        let label = peer_label_or_short(name, display_id);
        if self.needs_unlock() {
            let mut out = empty_outcome(
                "",
                "needs_unlock",
                format!("Unlock this device to stop remote control on {label}."),
            );
            out.capability = Some("control.kill".into());
            out.target_label = Some(label);
            out.tier = Some(u32::from(Tier::Kill.as_u8()));
            out.fresh_unlock_required = true;
            out.otp_required = false;
            out.prompt =
                Some("Fresh local unlock is required; no authenticator code is requested.".into());
            return Ok(out);
        }

        let mut req_id = [0u8; 16];
        getrandom::getrandom(&mut req_id).map_err(|e| anyhow!("CSPRNG failed: {e}"))?;
        let issued_at_unix_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
            .unwrap_or(0);
        let cmd = pb::Command {
            meta: Some(pb::RequestMeta {
                id: req_id.to_vec(),
                protocol_version: u32::from(PROTOCOL_VERSION),
                target_node: node_id.to_vec(),
                freshness_token: Vec::new(),
                user_id: String::new(),
                auth_method: pb::AuthMethod::DeviceUnlock as i32,
                origin: pb::Origin::QuickAction as i32,
                issued_at_unix_ms,
                dry_run: false,
            }),
            capability: "control.kill".into(),
            args: Vec::new(),
            batch_id: None,
        };
        self.record_active_request(&hex::encode(req_id), "");
        let frames = self
            .runtime
            .command_handler()
            .handle_command(self.local_ctx(), cmd)
            .await;
        let mut out = frames_to_outcome("", &frames);
        out.request_id = Some(hex::encode(req_id));
        out.capability = Some("control.kill".into());
        out.target_label = Some(label.clone());
        out.tier = Some(u32::from(Tier::Kill.as_u8()));
        out.dispatch_attempted = true;
        match out.result_status.as_deref() {
            Some("killed") => {
                out.status = "ok".into();
                out.message = "Remote control stopped.".into();
            }
            Some("kill_pending_non_interruptible") => {
                out.status = "ok".into();
                out.message =
                    "Remote control stopped. A package install is finishing in the background."
                        .into();
            }
            _ => {}
        }
        Ok(out)
    }

    /// Synchronously engages the local Tier 9 Halt latch (no unlock, no OTP).
    pub fn trigger_local_halt_core(&self) -> CommandOutcomeDto {
        if self.node.settings().require_auth_for_local_halt != 0 && self.needs_unlock() {
            let mut out = empty_outcome(
                "",
                "needs_unlock",
                "Unlock this device to engage local Halt.",
            );
            out.capability = Some("control.kill".into());
            out.tier = Some(u32::from(Tier::Kill.as_u8()));
            out.fresh_unlock_required = true;
            out.otp_required = false;
            out.prompt = Some("Fresh local unlock is required.".into());
            return out;
        }
        let mut pending_request_ids = Vec::new();
        let mut persisted = true;
        let mut audited = true;
        if let Some(engine) = &self.engine {
            let killed_ids = engine.trigger_local_halt();
            pending_request_ids = killed_ids.iter().map(hex::encode).collect();
            if let Some(tdb) = self.node.target_db() {
                persisted = tdb
                    .set_killed(true, Some(libofo_node::boottime_now_ms()))
                    .is_ok();
            }
            audited = self
                .node
                .audit_db()
                .append(
                    self.self_id(),
                    "control.kill",
                    ofo_proto::pb::Status::Killed as u32,
                    *blake3::hash(b"local-halt").as_bytes(),
                    libofo_node::boottime_now_ms(),
                )
                .is_ok();
            self.handler.sync_policy_from_db();
            if let Some(p) = self.pairing.as_ref() {
                p.close_window();
            }
        }
        if let Ok(mut auth) = self.auth.lock() {
            let _ = auth.lock();
        }
        // Stop any active microphone capture.
        if let Ok(mut active) = self.active_voice_surface.lock()
            && let Some(surface) = active.take()
        {
            let conn_id = self
                .surface_conns
                .lock()
                .ok()
                .and_then(|m| m.get(&surface).copied());
            if let Some(conn_id) = conn_id {
                let hooks = self
                    .voice_hooks
                    .lock()
                    .map(|h| h.clone())
                    .unwrap_or_default();
                if let Some(capture) = hooks.capture {
                    // Kept synchronous so Tier 9 Halt does not return before the mic closes
                    // (this function is also called from the sync native halt hook).
                    capture.stop(conn_id);
                }
                if let Ok(mut vc) = self.voice.try_lock() {
                    let _ = vc.cancel_capture(conn_id);
                }
            }
        }
        // Clear pending confirmations/clarifications on all known surfaces.
        let surfaces: Vec<String> = self
            .surface_by_challenge
            .lock()
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default();
        if let Ok(mut sessions) = self.sessions.lock() {
            for surface in surfaces {
                sessions.clear_surface(&UiSurfaceId::custom(surface));
            }
        }
        if let Ok(mut map) = self.surface_by_challenge.lock() {
            map.clear();
        }
        if let Ok(mut map) = self.pending_challenges.lock() {
            map.clear();
        }
        if let Ok(mut map) = self.active_requests.lock() {
            map.clear();
        }

        let kill_pending = !pending_request_ids.is_empty();
        let mut out = empty_outcome(
            "",
            if kill_pending {
                "kill_pending_non_interruptible"
            } else {
                "ok"
            },
            if kill_pending {
                "Remote control stopped on this device. A package install is finishing in the background."
            } else {
                "Remote control stopped on this device."
            },
        );
        out.capability = Some("control.kill".into());
        out.tier = Some(u32::from(Tier::Kill.as_u8()));
        out.result_status = Some(if kill_pending {
            "kill_pending_non_interruptible".into()
        } else {
            "killed".into()
        });
        out.pending_request_ids = pending_request_ids;
        if !persisted {
            out.message
                .push_str(" It could not be saved, so it may not survive a restart.");
        }
        if !audited {
            out.message.push_str(" The audit log could not be written.");
        }
        out
    }
}
