//! Target policy enforcement, concurrency pools, confirmation lifecycle, and Command/Plan dispatch.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use ofo_catalog::{CapabilityDef, CapabilityId, Tier};
use ofo_proto::{PROTOCOL_VERSION, pb};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};

use crate::adapters::{AdapterRegistry, ExecutionContext};
use crate::clock::{BoottimeClock, CONFIRMATION_TTL_MS, Clock};
use crate::policy::{
    NodeId, OtpError, OtpVerifier, PolicyDecision, RejectAllOtpVerifier, TargetPolicy,
};
use crate::stores::{
    ConfirmationError, ConfirmationStore, DedupState, DedupStore, FileRefStore,
    FreshnessTokenStore, PendingConfirmation, PendingStep,
};

const TIER01_MAX_CONCURRENT: usize = 10;
const TIER24_MAX_CONCURRENT: usize = 1;

/// Response produced by [`TargetEngine`] ready to wrap in `pb::Frame`.
#[derive(Debug, Clone, PartialEq)]
pub enum TargetResponse {
    Result(pb::Result),
    ConfirmationRequest(pb::ConfirmationRequest),
    Error(pb::Error),
}

impl TargetResponse {
    pub fn into_frame_body(self) -> pb::frame::Body {
        match self {
            Self::Result(r) => pb::frame::Body::Result(r),
            Self::ConfirmationRequest(c) => pb::frame::Body::ConfirmationRequest(c),
            Self::Error(e) => pb::frame::Body::Error(e),
        }
    }
}

#[derive(Debug)]
struct ActiveAction {
    controller_node_id: NodeId,
    batch_id: Option<Vec<u8>>,
    interruptible: bool,
    cancel_tx: watch::Sender<bool>,
}

struct ActiveActionGuard<'a> {
    active: &'a Mutex<HashMap<Vec<u8>, ActiveAction>>,
    request_id: Vec<u8>,
}

impl Drop for ActiveActionGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut map) = self.active.lock() {
            map.remove(&self.request_id);
        }
    }
}

/// Wrong codes allowed per challenge, on top of the verifier's own lockout.
pub const MAX_OTP_ATTEMPTS_PER_CHALLENGE: u8 = 3;

/// Challenges kept after a wrong code, with the number of failures so far.
type RetryMap = HashMap<(NodeId, [u8; 16]), (PendingConfirmation, u8)>;

/// Core Target execution engine enforcing policy, freshness, confirmations, dedup, and concurrency pools.
pub struct TargetEngine {
    node_id: NodeId,
    policy: Mutex<TargetPolicy>,
    clock: Arc<dyn Clock>,
    otp_verifier: Arc<dyn OtpVerifier>,
    adapters: Arc<AdapterRegistry>,
    file_refs: Mutex<FileRefStore>,
    confirmations: Mutex<ConfirmationStore>,
    otp_retries: Mutex<RetryMap>,
    freshness_tokens: Mutex<FreshnessTokenStore>,
    dedup: Mutex<DedupStore>,
    tier01_semaphore: Arc<Semaphore>,
    tier24_semaphore: Arc<Semaphore>,
    active_actions: Mutex<HashMap<Vec<u8>, ActiveAction>>,
}

impl TargetEngine {
    pub fn new(node_id: NodeId, adapters: AdapterRegistry) -> Self {
        Self {
            node_id,
            policy: Mutex::new(TargetPolicy::new()),
            clock: Arc::new(BoottimeClock),
            otp_verifier: Arc::new(RejectAllOtpVerifier),
            adapters: Arc::new(adapters),
            file_refs: Mutex::new(FileRefStore::new()),
            confirmations: Mutex::new(ConfirmationStore::new()),
            otp_retries: Mutex::new(HashMap::new()),
            freshness_tokens: Mutex::new(FreshnessTokenStore::new()),
            dedup: Mutex::new(DedupStore::new()),
            tier01_semaphore: Arc::new(Semaphore::new(TIER01_MAX_CONCURRENT)),
            tier24_semaphore: Arc::new(Semaphore::new(TIER24_MAX_CONCURRENT)),
            active_actions: Mutex::new(HashMap::new()),
        }
    }

    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    pub fn with_otp_verifier(mut self, verifier: Arc<dyn OtpVerifier>) -> Self {
        self.otp_verifier = verifier;
        self
    }

    pub fn with_policy(self, policy: TargetPolicy) -> Self {
        *self.policy.lock().expect("policy mutex poisoned") = policy;
        self
    }

    pub fn node_id(&self) -> NodeId {
        self.node_id
    }

    pub fn policy(&self) -> &Mutex<TargetPolicy> {
        &self.policy
    }

    pub fn adapters(&self) -> &AdapterRegistry {
        &self.adapters
    }

    pub fn build_manifest(&self) -> (pb::CapabilityList, [u8; 32]) {
        let list = self.adapters.build_manifest();
        let (_, hash) = list.encode_with_manifest_hash();
        (list, hash)
    }

    /// Issues a new 16-byte `freshness_token` bound to `controller_node_id` (local session).
    pub fn issue_freshness_token(&self, controller_node_id: NodeId) -> Result<[u8; 16], pb::Error> {
        self.issue_session_freshness_token(controller_node_id, None)
    }

    /// Issues a new 16-byte `freshness_token` bound to `(controller_node_id, session_id)`.
    pub fn issue_session_freshness_token(
        &self,
        controller_node_id: NodeId,
        session_id: Option<u64>,
    ) -> Result<[u8; 16], pb::Error> {
        let now_ms = self.clock.now_ms();
        self.freshness_tokens
            .lock()
            .expect("freshness mutex poisoned")
            .issue_for_session(controller_node_id, session_id, now_ms)
            .map_err(|_| make_error(Vec::new(), pb::ErrorCode::Denied, "Failed to issue token."))
    }

    /// Discards all `freshness_token`s bound to `(controller_node_id, session_id)` on session close.
    pub fn discard_session_tokens(&self, controller_node_id: &NodeId, session_id: u64) {
        self.freshness_tokens
            .lock()
            .expect("freshness mutex poisoned")
            .discard_session(controller_node_id, session_id);
    }

    /// Handles a single `pb::Command` from an authenticated `controller_node_id`.
    pub async fn handle_command(
        &self,
        controller_node_id: NodeId,
        cmd: pb::Command,
    ) -> TargetResponse {
        self.handle_command_in_session(controller_node_id, None, cmd)
            .await
    }

    /// Handles a single `pb::Command` bound to an optional transport `session_id`.
    pub async fn handle_command_in_session(
        &self,
        controller_node_id: NodeId,
        session_id: Option<u64>,
        cmd: pb::Command,
    ) -> TargetResponse {
        let Some(meta) = cmd.meta.as_ref() else {
            return TargetResponse::Error(make_error(
                Vec::new(),
                pb::ErrorCode::InvalidArgs,
                "Command is missing request metadata.",
            ));
        };

        let request_id = meta.id.clone();
        let Ok(cmd_id_arr) = <[u8; 16]>::try_from(request_id.as_slice()) else {
            return TargetResponse::Error(make_error(
                request_id,
                pb::ErrorCode::InvalidArgs,
                "Request ID must be 16 bytes.",
            ));
        };

        if let Err(err) = self.validate_meta(meta) {
            return TargetResponse::Error(err);
        }

        let Some(def) = ofo_catalog::lookup(&cmd.capability) else {
            return TargetResponse::Error(make_error(
                request_id,
                pb::ErrorCode::UnknownCapability,
                "This target does not recognize that action.",
            ));
        };

        // Policy check before touching dedup or execution.
        if let Err(err) = self.authorize_defs(&controller_node_id, &request_id, &[def]) {
            return TargetResponse::Error(err);
        }

        // Command ID deduplication.
        let now_ms = self.clock.now_ms();
        if let Some(existing) =
            self.check_dedup(&controller_node_id, &cmd_id_arr, &request_id, now_ms)
        {
            return existing;
        }

        // Freshness token check (bypassed strictly for Tier 9 `control.kill`).
        if !def.bypasses_freshness_token() {
            let valid = self
                .freshness_tokens
                .lock()
                .expect("freshness mutex poisoned")
                .validate_for_session(
                    &controller_node_id,
                    session_id,
                    &meta.freshness_token,
                    now_ms,
                );
            if !valid {
                return TargetResponse::Error(make_error(
                    request_id,
                    pb::ErrorCode::StaleToken,
                    "Session token expired. Refresh and resend the request.",
                ));
            }
        }

        // Handle Tier 9 `control.kill` immediately, bypassing concurrency pools.
        if def.cap_id == CapabilityId::ControlKill {
            if let Err(err) = def.validate_proto_args(&cmd.args) {
                return TargetResponse::Error(make_error(
                    request_id,
                    pb::ErrorCode::InvalidArgs,
                    err.to_string(),
                ));
            }
            let res = self.execute_control_kill(&request_id, meta.dry_run);
            self.record_dedup_result(controller_node_id, cmd_id_arr, &res);
            return TargetResponse::Result(res);
        }

        // Validate arguments, allowlisted choices, prerequisites, and `file_ref` pre-checks.
        if let Err(failure) = self.adapters.validate_step(
            &controller_node_id,
            def,
            &cmd.args,
            self.clock.as_ref(),
            &self.file_refs,
        ) {
            return TargetResponse::Error(make_error(request_id, failure.code, failure.message));
        }

        let steps = vec![PendingStep {
            capability: cmd.capability,
            args: cmd.args,
        }];

        self.dispatch_validated_steps(
            controller_node_id,
            cmd_id_arr,
            request_id,
            cmd.batch_id,
            meta.dry_run,
            def.tier,
            def.interruptible,
            def.timeout_ms,
            vec![def],
            steps,
        )
        .await
    }

    /// Handles a single-Target ordered `pb::Plan` from an authenticated `controller_node_id`.
    pub async fn handle_plan(&self, controller_node_id: NodeId, plan: pb::Plan) -> TargetResponse {
        self.handle_plan_in_session(controller_node_id, None, plan)
            .await
    }

    /// Handles a single-Target ordered `pb::Plan` bound to an optional transport `session_id`.
    pub async fn handle_plan_in_session(
        &self,
        controller_node_id: NodeId,
        session_id: Option<u64>,
        plan: pb::Plan,
    ) -> TargetResponse {
        let Some(meta) = plan.meta.as_ref() else {
            return TargetResponse::Error(make_error(
                Vec::new(),
                pb::ErrorCode::InvalidArgs,
                "Plan is missing request metadata.",
            ));
        };

        let request_id = meta.id.clone();
        let Ok(plan_id_arr) = <[u8; 16]>::try_from(request_id.as_slice()) else {
            return TargetResponse::Error(make_error(
                request_id,
                pb::ErrorCode::InvalidArgs,
                "Plan ID must be 16 bytes.",
            ));
        };

        if let Err(err) = self.validate_meta(meta) {
            return TargetResponse::Error(err);
        }

        if plan.steps.is_empty() {
            return TargetResponse::Error(make_error(
                request_id,
                pb::ErrorCode::InvalidArgs,
                "Plan must contain at least one step.",
            ));
        }

        let mut defs = Vec::with_capacity(plan.steps.len());
        let mut max_tier = Tier::Read;
        let mut all_interruptible = true;
        let mut total_timeout_ms: u32 = 0;

        for step in &plan.steps {
            let Some(def) = ofo_catalog::lookup(&step.capability) else {
                return TargetResponse::Error(make_error(
                    request_id,
                    pb::ErrorCode::UnknownCapability,
                    "This target does not recognize one of the plan actions.",
                ));
            };
            if def.cap_id == CapabilityId::ControlKill {
                return TargetResponse::Error(make_error(
                    request_id,
                    pb::ErrorCode::InvalidArgs,
                    "control.kill must be sent as a standalone command, not inside a plan.",
                ));
            }
            if def.tier > max_tier {
                max_tier = def.tier;
            }
            all_interruptible &= def.interruptible;
            total_timeout_ms = total_timeout_ms.saturating_add(def.timeout_ms);
            defs.push(def);
        }

        if let Err(err) = self.authorize_defs(&controller_node_id, &request_id, &defs) {
            return TargetResponse::Error(err);
        }

        let now_ms = self.clock.now_ms();
        if let Some(existing) =
            self.check_dedup(&controller_node_id, &plan_id_arr, &request_id, now_ms)
        {
            return existing;
        }

        let valid = self
            .freshness_tokens
            .lock()
            .expect("freshness mutex poisoned")
            .validate_for_session(
                &controller_node_id,
                session_id,
                &meta.freshness_token,
                now_ms,
            );
        if !valid {
            return TargetResponse::Error(make_error(
                request_id,
                pb::ErrorCode::StaleToken,
                "Session token expired. Refresh and resend the request.",
            ));
        }

        for (def, step) in defs.iter().zip(plan.steps.iter()) {
            if let Err(failure) = self.adapters.validate_step(
                &controller_node_id,
                def,
                &step.args,
                self.clock.as_ref(),
                &self.file_refs,
            ) {
                return TargetResponse::Error(make_error(
                    request_id,
                    failure.code,
                    failure.message,
                ));
            }
        }

        let pending_steps = plan
            .steps
            .into_iter()
            .map(|s| PendingStep {
                capability: s.capability,
                args: s.args,
            })
            .collect();

        self.dispatch_validated_steps(
            controller_node_id,
            plan_id_arr,
            request_id,
            None,
            meta.dry_run,
            max_tier,
            all_interruptible,
            total_timeout_ms,
            defs,
            pending_steps,
        )
        .await
    }

    /// Handles a `pb::ConfirmationReply` bound to `(controller_node_id, challenge_id)` across reconnects.
    pub async fn handle_confirmation_reply(
        &self,
        controller_node_id: NodeId,
        mut reply: pb::ConfirmationReply,
    ) -> TargetResponse {
        // Wrap the OTP in Zeroizing so all verification early-returns wipe the Ofo-owned copy.
        let reply_otp = zeroize::Zeroizing::new(reply.otp.take());
        let Ok(challenge_arr) = <[u8; 16]>::try_from(reply.challenge_id.as_slice()) else {
            return TargetResponse::Error(make_error(
                Vec::new(),
                pb::ErrorCode::InvalidArgs,
                "Confirmation challenge ID must be 16 bytes.",
            ));
        };

        let now_ms = self.clock.now_ms();
        let retried = {
            let mut retries = self.otp_retries.lock().expect("otp retries mutex poisoned");
            // The original expiry still applies: a retry never extends a challenge.
            retries
                .retain(|_, (p, _)| now_ms.saturating_sub(p.created_at_ms) <= CONFIRMATION_TTL_MS);
            retries.remove(&(controller_node_id, challenge_arr))
        };
        let (pending, failures) = match retried {
            Some(entry) => entry,
            None => {
                let taken = match self
                    .confirmations
                    .lock()
                    .expect("confirmations mutex poisoned")
                    .take(&controller_node_id, &challenge_arr, now_ms)
                {
                    Ok(p) => p,
                    Err(ConfirmationError::Expired) | Err(ConfirmationError::NotFound) => {
                        return TargetResponse::Error(make_error(
                            Vec::new(),
                            pb::ErrorCode::ChallengeExpired,
                            "Confirmation request expired or was already used.",
                        ));
                    }
                    Err(_) => {
                        return TargetResponse::Error(make_error(
                            Vec::new(),
                            pb::ErrorCode::Denied,
                            "Confirmation request could not be processed.",
                        ));
                    }
                };
                (taken, 0)
            }
        };

        let request_id = pending.request_id.clone();
        let req_id_arr = <[u8; 16]>::try_from(request_id.as_slice()).ok();

        let mut defs = Vec::with_capacity(pending.steps.len());
        for step in &pending.steps {
            let Some(def) = ofo_catalog::lookup(&step.capability) else {
                let err = make_error(
                    request_id,
                    pb::ErrorCode::UnknownCapability,
                    "Capability is no longer available.",
                );
                if let Some(id) = req_id_arr {
                    self.record_dedup_error(controller_node_id, id, &err);
                }
                return TargetResponse::Error(err);
            };
            defs.push(def);
        }

        // Re-verify TargetPolicy in case kill or revocation occurred while waiting for reply.
        if let Err(err) = self.authorize_defs(&controller_node_id, &request_id, &defs) {
            if let Some(id) = req_id_arr {
                self.record_dedup_error(controller_node_id, id, &err);
            }
            return TargetResponse::Error(err);
        }

        if !reply.approved {
            let res = pb::Result {
                request_id,
                status: pb::Status::Denied as i32,
                values: Vec::new(),
                files: Vec::new(),
                items: Vec::new(),
                pending_request_ids: Vec::new(),
            };
            if let Some(id) = req_id_arr {
                self.record_dedup_result(controller_node_id, id, &res);
            }
            return TargetResponse::Result(res);
        }

        // Verify Tier 3 / Tier 4 authenticator-app OTP before acquiring the exclusive Tier 2-4 semaphore.
        match pending.kind {
            pb::ChallengeKind::OtpStandard => {
                let Some(otp) = reply_otp.as_deref() else {
                    let err = make_error(
                        request_id,
                        pb::ErrorCode::BadOtp,
                        "Enter your Standard authenticator code to run this action.",
                    );
                    let retry = self.keep_for_retry(&pending, failures);
                    // Leave the dedup state as "awaiting confirmation" while retries remain.
                    if !retry && let Some(id) = req_id_arr {
                        self.record_dedup_error(controller_node_id, id, &err);
                    }
                    return TargetResponse::Error(err);
                };
                if let Err(otp_err) = self
                    .otp_verifier
                    .verify_standard_otp(&controller_node_id, otp)
                {
                    let err = map_otp_error(request_id, otp_err);
                    let retry =
                        otp_err == OtpError::BadOtp && self.keep_for_retry(&pending, failures);
                    // Leave the dedup state as "awaiting confirmation" while retries remain.
                    if !retry && let Some(id) = req_id_arr {
                        self.record_dedup_error(controller_node_id, id, &err);
                    }
                    return TargetResponse::Error(err);
                }
            }
            pb::ChallengeKind::OtpElevated => {
                let Some(otp) = reply_otp.as_deref() else {
                    let err = make_error(
                        request_id,
                        pb::ErrorCode::BadOtp,
                        "Enter your Elevated authenticator code to run this action.",
                    );
                    let retry = self.keep_for_retry(&pending, failures);
                    // Leave the dedup state as "awaiting confirmation" while retries remain.
                    if !retry && let Some(id) = req_id_arr {
                        self.record_dedup_error(controller_node_id, id, &err);
                    }
                    return TargetResponse::Error(err);
                };
                if let Err(otp_err) = self
                    .otp_verifier
                    .verify_elevated_otp(&controller_node_id, otp)
                {
                    let err = map_otp_error(request_id, otp_err);
                    let retry =
                        otp_err == OtpError::BadOtp && self.keep_for_retry(&pending, failures);
                    // Leave the dedup state as "awaiting confirmation" while retries remain.
                    if !retry && let Some(id) = req_id_arr {
                        self.record_dedup_error(controller_node_id, id, &err);
                    }
                    return TargetResponse::Error(err);
                }
            }
            pb::ChallengeKind::Confirm | pb::ChallengeKind::Unspecified => {}
        }

        // Acquire the Tier 2-4 exclusive semaphore ONLY AFTER policy and approval pass.
        let Ok(permit) = self.tier24_semaphore.clone().try_acquire_owned() else {
            let err = make_error(
                request_id,
                pb::ErrorCode::Busy,
                "Another mutating action is already running on this target.",
            );
            if let Some(id) = req_id_arr {
                self.record_dedup_error(controller_node_id, id, &err);
            }
            return TargetResponse::Error(err);
        };

        let response = self
            .execute_steps(
                controller_node_id,
                request_id,
                pending.batch_id,
                pending.dry_run,
                pending.interruptible,
                defs,
                pending.steps,
                permit,
            )
            .await;

        if let Some(id) = req_id_arr {
            match &response {
                TargetResponse::Result(r) => self.record_dedup_result(controller_node_id, id, r),
                TargetResponse::Error(e) => self.record_dedup_error(controller_node_id, id, e),
                TargetResponse::ConfirmationRequest(_) => {}
            }
        }
        response
    }

    /// Keeps a challenge after a wrong code until its attempts run out.
    fn keep_for_retry(&self, pending: &PendingConfirmation, failures: u8) -> bool {
        let failures = failures.saturating_add(1);
        if failures >= MAX_OTP_ATTEMPTS_PER_CHALLENGE {
            return false;
        }
        self.otp_retries
            .lock()
            .expect("otp retries mutex poisoned")
            .insert(
                (pending.controller_node_id, pending.challenge_id),
                (pending.clone(), failures),
            );
        true
    }

    /// Cancels active interruptible Actions belonging to `controller_node_id` matching `request_id` or `batch_id`.
    /// Non-interruptible Actions (e.g. `pkg.install`) are never killed by `Cancel`.
    /// Synchronously engages the local Tier 9 Halt latch: blocks all new remote work and
    /// signals cancellation to interruptible active Actions. Returns pending non-interruptible
    /// request IDs (for example an in-flight `pkg.install`). Requires neither unlock nor OTP.
    pub fn trigger_local_halt(&self) -> Vec<Vec<u8>> {
        self.policy
            .lock()
            .expect("policy mutex poisoned")
            .set_remote_control_killed(true);

        let mut pending_request_ids = Vec::new();
        let active = self.active_actions.lock().expect("active_actions poisoned");
        for (req_id, action) in active.iter() {
            if action.interruptible {
                let _ = action.cancel_tx.send(true);
            } else {
                pending_request_ids.push(req_id.clone());
            }
        }
        pending_request_ids
    }

    pub fn handle_cancel(&self, controller_node_id: NodeId, cancel: pb::Cancel) -> usize {
        let Some(what) = cancel.what else {
            return 0;
        };
        let active = self.active_actions.lock().expect("active_actions poisoned");
        let mut signalled = 0usize;

        for (req_id, action) in active.iter() {
            if action.controller_node_id != controller_node_id || !action.interruptible {
                continue;
            }
            let matched = match &what {
                pb::cancel::What::RequestId(target_req) => req_id == target_req,
                pb::cancel::What::BatchId(target_batch) => {
                    action.batch_id.as_deref() == Some(target_batch.as_slice())
                }
            };
            if matched {
                let _ = action.cancel_tx.send(true);
                signalled += 1;
            }
        }

        signalled
    }

    #[allow(clippy::too_many_arguments)]
    async fn dispatch_validated_steps(
        &self,
        controller_node_id: NodeId,
        cmd_id_arr: [u8; 16],
        request_id: Vec<u8>,
        batch_id: Option<Vec<u8>>,
        dry_run: bool,
        max_tier: Tier,
        interruptible: bool,
        timeout_ms: u32,
        defs: Vec<&'static CapabilityDef>,
        steps: Vec<PendingStep>,
    ) -> TargetResponse {
        if max_tier <= Tier::Reversible {
            let Ok(permit) = self.tier01_semaphore.clone().try_acquire_owned() else {
                return TargetResponse::Error(make_error(
                    request_id,
                    pb::ErrorCode::Busy,
                    "This target is handling too many concurrent requests. Try again shortly.",
                ));
            };
            {
                let now_ms = self.clock.now_ms();
                let mut dedup = self.dedup.lock().expect("dedup mutex poisoned");
                if let Err(existing) = dedup.insert_if_absent(
                    controller_node_id,
                    cmd_id_arr,
                    DedupState::InFlight,
                    now_ms,
                ) {
                    drop(permit);
                    return dedup_state_to_response(request_id, existing);
                }
            }

            let response = self
                .execute_steps(
                    controller_node_id,
                    request_id,
                    batch_id,
                    dry_run,
                    interruptible,
                    defs,
                    steps,
                    permit,
                )
                .await;

            match &response {
                TargetResponse::Result(r) => {
                    self.record_dedup_result(controller_node_id, cmd_id_arr, r)
                }
                TargetResponse::Error(e) => {
                    self.record_dedup_error(controller_node_id, cmd_id_arr, e)
                }
                TargetResponse::ConfirmationRequest(_) => {}
            }
            return response;
        }

        // Tiers 2-4: Do NOT acquire `tier24_semaphore` until confirmation & OTP succeed.
        let kind = match max_tier {
            Tier::Disruptive => pb::ChallengeKind::Confirm,
            Tier::Destructive => pb::ChallengeKind::OtpStandard,
            Tier::Privileged => pb::ChallengeKind::OtpElevated,
            _ => pb::ChallengeKind::Confirm,
        };

        let now_ms = self.clock.now_ms();
        let pending = match self
            .confirmations
            .lock()
            .expect("confirmations mutex poisoned")
            .insert(
                controller_node_id,
                request_id.clone(),
                batch_id,
                kind,
                max_tier,
                interruptible,
                timeout_ms,
                dry_run,
                steps.clone(),
                now_ms,
            ) {
            Ok(p) => p,
            Err(ConfirmationError::TooManyPending) => {
                return TargetResponse::Error(make_error(
                    request_id,
                    pb::ErrorCode::Busy,
                    "Too many confirmation prompts are already waiting. Answer or wait for one to expire.",
                ));
            }
            Err(_) => {
                return TargetResponse::Error(make_error(
                    request_id,
                    pb::ErrorCode::Denied,
                    "Could not create confirmation prompt.",
                ));
            }
        };

        let req = pb::ConfirmationRequest {
            challenge_id: pending.challenge_id.to_vec(),
            request_id: request_id.clone(),
            kind: kind as i32,
            steps: steps
                .into_iter()
                .map(|s| pb::Step {
                    capability: s.capability,
                    args: s.args,
                })
                .collect(),
            ttl_ms: CONFIRMATION_TTL_MS as u32,
        };

        {
            let mut dedup = self.dedup.lock().expect("dedup mutex poisoned");
            if let Err(existing) = dedup.insert_if_absent(
                controller_node_id,
                cmd_id_arr,
                DedupState::AwaitingConfirmation(req.clone()),
                now_ms,
            ) {
                // Roll back newly inserted challenge on concurrent duplicate race.
                let _ = self
                    .confirmations
                    .lock()
                    .expect("confirmations mutex poisoned")
                    .take(&controller_node_id, &pending.challenge_id, now_ms);
                return dedup_state_to_response(request_id, existing);
            }
        }

        TargetResponse::ConfirmationRequest(req)
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_steps(
        &self,
        controller_node_id: NodeId,
        request_id: Vec<u8>,
        batch_id: Option<Vec<u8>>,
        dry_run: bool,
        interruptible: bool,
        defs: Vec<&'static CapabilityDef>,
        steps: Vec<PendingStep>,
        _permit: OwnedSemaphorePermit,
    ) -> TargetResponse {
        let (cancel_tx, cancel_rx) = watch::channel(false);
        {
            let mut active = self.active_actions.lock().expect("active_actions poisoned");
            active.insert(
                request_id.clone(),
                ActiveAction {
                    controller_node_id,
                    batch_id,
                    interruptible,
                    cancel_tx,
                },
            );
        }
        let _guard = ActiveActionGuard {
            active: &self.active_actions,
            request_id: request_id.clone(),
        };

        let mut last_result = pb::Result {
            request_id: request_id.clone(),
            status: pb::Status::Ok as i32,
            values: Vec::new(),
            files: Vec::new(),
            items: Vec::new(),
            pending_request_ids: Vec::new(),
        };

        for (def, step) in defs.into_iter().zip(steps) {
            if interruptible && *cancel_rx.borrow() {
                return TargetResponse::Result(pb::Result {
                    request_id,
                    status: pb::Status::Cancelled as i32,
                    values: Vec::new(),
                    files: Vec::new(),
                    items: Vec::new(),
                    pending_request_ids: Vec::new(),
                });
            }

            let ctx = ExecutionContext {
                controller_node_id,
                request_id: &request_id,
                dry_run,
                clock: self.clock.as_ref(),
                file_refs: &self.file_refs,
                cancel_rx: cancel_rx.clone(),
            };

            match self.adapters.execute_step(def, &step.args, ctx).await {
                Ok(res) => {
                    let status = res.status;
                    last_result = res;
                    if status != pb::Status::Ok as i32 {
                        break;
                    }
                }
                Err(failure) => {
                    return TargetResponse::Error(make_error(
                        request_id,
                        failure.code,
                        failure.message,
                    ));
                }
            }
        }

        TargetResponse::Result(last_result)
    }

    fn execute_control_kill(&self, request_id: &[u8], dry_run: bool) -> pb::Result {
        if dry_run {
            return pb::Result {
                request_id: request_id.to_vec(),
                status: pb::Status::Ok as i32,
                values: vec![
                    pb::Arg {
                        name: "dry_run".into(),
                        value: Some(pb::arg::Value::BoolValue(true)),
                    },
                    pb::Arg {
                        name: "capability".into(),
                        value: Some(pb::arg::Value::StringValue("control.kill".into())),
                    },
                ],
                files: Vec::new(),
                items: Vec::new(),
                pending_request_ids: Vec::new(),
            };
        }

        self.policy
            .lock()
            .expect("policy mutex poisoned")
            .set_remote_control_killed(true);

        let mut pending_request_ids = Vec::new();
        {
            let active = self.active_actions.lock().expect("active_actions poisoned");
            for (req_id, action) in active.iter() {
                if action.interruptible {
                    let _ = action.cancel_tx.send(true);
                } else {
                    pending_request_ids.push(req_id.clone());
                }
            }
        }

        let status = if pending_request_ids.is_empty() {
            pb::Status::Killed
        } else {
            pb::Status::KillPendingNonInterruptible
        };

        pb::Result {
            request_id: request_id.to_vec(),
            status: status as i32,
            values: Vec::new(),
            files: Vec::new(),
            items: Vec::new(),
            pending_request_ids,
        }
    }

    fn validate_meta(&self, meta: &pb::RequestMeta) -> Result<(), pb::Error> {
        if meta.protocol_version != u32::from(PROTOCOL_VERSION) {
            return Err(make_error(
                meta.id.clone(),
                pb::ErrorCode::UnsupportedVersion,
                "Unsupported protocol version.",
            ));
        }
        if meta.target_node.as_slice() != self.node_id {
            return Err(make_error(
                meta.id.clone(),
                pb::ErrorCode::Denied,
                "Request target does not match this node.",
            ));
        }
        Ok(())
    }

    fn authorize_defs(
        &self,
        controller_node_id: &NodeId,
        request_id: &[u8],
        defs: &[&'static CapabilityDef],
    ) -> Result<(), pb::Error> {
        let policy = self.policy.lock().expect("policy mutex poisoned");
        for def in defs {
            let decision = policy.authorize(controller_node_id, def);
            if decision != PolicyDecision::Allowed {
                let code = match decision {
                    PolicyDecision::RemoteControlKilled => pb::ErrorCode::Killed,
                    _ => pb::ErrorCode::Denied,
                };
                return Err(make_error(
                    request_id.to_vec(),
                    code,
                    decision.refusal_message(def.id),
                ));
            }
        }
        Ok(())
    }

    fn check_dedup(
        &self,
        controller_node_id: &NodeId,
        cmd_id_arr: &[u8; 16],
        request_id: &[u8],
        now_ms: u64,
    ) -> Option<TargetResponse> {
        let state = self.dedup.lock().expect("dedup mutex poisoned").get(
            controller_node_id,
            cmd_id_arr,
            now_ms,
        )?;
        Some(dedup_state_to_response(request_id.to_vec(), state))
    }

    fn record_dedup_result(&self, controller_node_id: NodeId, id: [u8; 16], res: &pb::Result) {
        let now_ms = self.clock.now_ms();
        self.dedup.lock().expect("dedup mutex poisoned").update(
            controller_node_id,
            id,
            DedupState::CompletedResult(res.clone()),
            now_ms,
        );
    }

    fn record_dedup_error(&self, controller_node_id: NodeId, id: [u8; 16], err: &pb::Error) {
        let now_ms = self.clock.now_ms();
        self.dedup.lock().expect("dedup mutex poisoned").update(
            controller_node_id,
            id,
            DedupState::CompletedError(err.clone()),
            now_ms,
        );
    }
}

fn dedup_state_to_response(request_id: Vec<u8>, state: DedupState) -> TargetResponse {
    match state {
        DedupState::InFlight => TargetResponse::Error(make_error(
            request_id,
            pb::ErrorCode::Busy,
            "This request is already in progress.",
        )),
        DedupState::AwaitingConfirmation(req) => TargetResponse::ConfirmationRequest(req),
        DedupState::CompletedResult(res) => TargetResponse::Result(res),
        DedupState::CompletedError(err) => TargetResponse::Error(err),
    }
}

fn map_otp_error(request_id: Vec<u8>, err: OtpError) -> pb::Error {
    match err {
        OtpError::MissingOtp | OtpError::BadOtp => make_error(
            request_id,
            pb::ErrorCode::BadOtp,
            "The authenticator code was not accepted.",
        ),
        OtpError::LockedOut => make_error(
            request_id,
            pb::ErrorCode::LockedOut,
            "Too many failed authenticator attempts. Try again after the lockout ends.",
        ),
        OtpError::Unavailable => make_error(
            request_id,
            pb::ErrorCode::Denied,
            "Authenticator verification is not configured on this target.",
        ),
    }
}

fn make_error(request_id: Vec<u8>, code: pb::ErrorCode, message: impl Into<String>) -> pb::Error {
    pb::Error {
        request_id,
        code: code as i32,
        message: message.into(),
    }
}
