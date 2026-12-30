//! Public FFI API surface for `crates/ofo-ffi` (consumed by `flutter_rust_bridge` codegen).
//!
//! All DTOs use explicit fixed-width integers (never `usize`) for 32-bit `armeabi-v7a` safety.
//! No private keys, raw audio buffers, or unredacted transcripts cross this boundary.

use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{Result, anyhow, bail};

use crate::embedded::EmbeddedNode;
use crate::frb_generated::StreamSink;

static NODE: OnceLock<Mutex<Option<Arc<EmbeddedNode>>>> = OnceLock::new();
static START_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn node_slot() -> &'static Mutex<Option<Arc<EmbeddedNode>>> {
    NODE.get_or_init(|| Mutex::new(None))
}

fn current_node() -> Result<Arc<EmbeddedNode>> {
    node_slot()
        .lock()
        .map_err(|_| anyhow!("Node state mutex poisoned."))?
        .clone()
        .ok_or_else(|| anyhow!("Node is not running."))
}

/// Non-blocking accessor for native C/JNI entrypoints (called outside a FRB future).
pub(crate) fn current_node_sync() -> Option<Arc<EmbeddedNode>> {
    node_slot().lock().ok().and_then(|g| g.clone())
}

#[derive(Clone, Debug)]
pub struct NodeStatusDto {
    pub running: bool,
    pub mode: String,
    pub node_id: String,
    pub display_id: String,
    pub node_id_hex: String,
    pub short_node_id: String,
    pub node_id_phrase: String,
    pub visibility: Option<String>,
    pub killed: bool,
    pub peer_count: u32,
    pub controller_role: bool,
    pub target_role: bool,
    pub listen_addr: Option<String>,
    pub mdns_label: Option<String>,
    pub active_profile_id: Option<String>,
    pub active_profile_name: Option<String>,
    pub active_target_node_id: Option<String>,
    pub local_unlocked: bool,
    pub local_unlock_remaining_ms: u64,
    pub voice_enrolled: bool,
    pub models_configured: bool,
    pub version: String,
    pub platform: String,
}

#[derive(Clone, Debug)]
pub struct CommandOutcomeDto {
    pub status: String,
    pub message: String,
    pub surface_id: String,
    pub request_id: Option<String>,
    pub capability: Option<String>,
    pub target_label: Option<String>,
    pub tier: Option<u32>,
    pub challenge_id: Option<String>,
    pub challenge_kind: Option<String>,
    pub prompt: Option<String>,
    pub fresh_unlock_required: bool,
    pub otp_required: bool,
    pub dispatch_attempted: bool,
    pub result_status: Option<String>,
    pub pending_request_ids: Vec<String>,
    pub error_code: Option<String>,
}

#[derive(Clone, Debug)]
pub struct PeerDto {
    pub node_id: String,
    pub node_id_hex: String,
    pub name: String,
    pub phrase: String,
    pub role: String,
    pub revoked: bool,
    pub active_target: bool,
    pub otp_enrolled: bool,
    pub last_seen_unix_ms: u64,
    pub platform: String,
    pub version: String,
    pub controller_version: String,
    pub target_version: String,
}

#[derive(Clone, Debug)]
pub struct PairingStartDto {
    pub role: String,
    pub pattern: String,
    pub timeout_secs: u32,
    pub remaining_ms: u64,
    pub listen_addrs: Vec<String>,
    pub qr_payload: Option<String>,
    pub pending_sas: bool,
    pub peer_display_id: Option<String>,
    pub sas_code: Option<String>,
    pub message: String,
}

#[derive(Clone, Debug)]
pub struct PairingStatusDto {
    pub active: bool,
    pub role: Option<String>,
    pub pattern: Option<String>,
    pub remaining_ms: u64,
    pub pending_sas: bool,
    pub peer_display_id: Option<String>,
    pub sas_code: Option<String>,
    pub last_peer_display_id: Option<String>,
    pub last_error: Option<String>,
    pub message: String,
}

#[derive(Clone)]
pub struct OtpEnrollmentDto {
    pub controller_node_id: String,
    pub controller_node_id_hex: String,
    pub secret_base32: String,
    pub otpauth_uri: String,
    pub digits: u32,
    pub period_secs: u64,
    pub algorithm: String,
    pub tier: String,
}

impl std::fmt::Debug for OtpEnrollmentDto {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OtpEnrollmentDto")
            .field("controller_node_id", &self.controller_node_id)
            .field("secret_base32", &"[redacted]")
            .field("otpauth_uri", &"[redacted]")
            .field("tier", &self.tier)
            .finish()
    }
}

#[derive(Clone, Debug)]
pub struct GrantEntryDto {
    pub controller_node_id: String,
    pub controller_node_id_hex: String,
    pub capability: String,
    pub grant: String,
    pub label: String,
}

#[derive(Clone, Debug)]
pub struct CapabilityDto {
    pub id: String,
    pub summary: String,
    pub consequence: Option<String>,
    pub tier: u8,
    pub tier_label: String,
    pub minimum_grant: String,
    pub utterance_templates: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct ProfileDto {
    pub id: String,
    pub name: String,
    pub role: String,
    pub created_at_unix_ms: u64,
    pub active: bool,
}

#[derive(Clone, Debug)]
pub struct AuditEntryDto {
    pub seq: u64,
    pub actor_node_id: String,
    pub capability: String,
    pub status_code: u32,
    pub payload_digest: String,
    pub prev_hash: String,
    pub entry_hash: String,
    pub recorded_at_boottime_ms: u64,
    pub recorded_at_unix_ms: u64,
    pub actor_mode: String,
}

#[derive(Clone, Debug)]
pub struct AuditPageDto {
    pub status: String,
    pub entries: Vec<AuditEntryDto>,
    pub next_cursor: u64,
    pub has_more: bool,
    pub integrity_ok: bool,
    pub integrity_message: Option<String>,
}

#[derive(Clone, Debug)]
pub struct AuditIntegrityDto {
    pub status: String,
    pub verified: bool,
    pub anchor_seq: u64,
    pub entry_count: u64,
    pub tip_seq: Option<u64>,
    pub message: Option<String>,
}

#[derive(Clone, Debug)]
pub struct AuditExportDto {
    pub status: String,
    pub exported_json: Option<String>,
    pub entry_count: u64,
    pub verified: bool,
    pub message: Option<String>,
}

#[derive(Clone, Debug)]
pub struct LocalAuthStatusDto {
    pub unlocked: bool,
    pub remaining_ms: u64,
    pub window_ms: u64,
}

#[derive(Clone, Debug)]
pub struct VoicePublicEventDto {
    pub kind: String,
    pub active: Option<bool>,
    pub target_tier: Option<u32>,
    pub hypothesis_count: Option<u32>,
    pub vad_ms: Option<u64>,
    pub stt_ms: Option<u64>,
    pub total_ms: Option<u64>,
    pub succeeded: Option<bool>,
}

#[derive(Clone)]
pub struct VoicePreviewDto {
    pub surface_id: String,
    pub heard_text: String,
    pub dispatched_message: String,
    pub confidence: Option<f32>,
    pub hypothesis_gate: Option<String>,
    pub speaker_gate: Option<String>,
    pub challenge_id: Option<String>,
    pub otp_required: bool,
    pub tier: Option<u8>,
}

impl std::fmt::Debug for VoicePreviewDto {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VoicePreviewDto")
            .field("surface_id", &self.surface_id)
            .field("heard_text", &"[ephemeral]")
            .field("dispatched_message", &"[ephemeral]")
            .field("confidence", &self.confidence)
            .field("hypothesis_gate", &self.hypothesis_gate)
            .field("speaker_gate", &self.speaker_gate)
            .field("has_challenge", &self.challenge_id.is_some())
            .field("otp_required", &self.otp_required)
            .field("tier", &self.tier)
            .finish()
    }
}

#[derive(Clone, Debug)]
pub struct VoiceSessionDto {
    pub surface_id: String,
    pub mic_active: bool,
    pub processing: bool,
}

// ---------------------------------------------------------------------------
// 1. Node lifecycle & identity
// ---------------------------------------------------------------------------

/// Starts the embedded Node (`mode` is `controller`, `target`, or `dual`).
pub async fn start_node(data_dir: String, mode: String) -> Result<NodeStatusDto> {
    let _guard = START_LOCK.lock().await;
    if node_slot()
        .lock()
        .map_err(|_| anyhow!("Node state mutex poisoned."))?
        .is_some()
    {
        bail!("Node is already running.");
    }
    if data_dir.trim().is_empty() {
        bail!("A data directory is required.");
    }
    let parsed_mode = libofo_node::NodeMode::parse(mode.trim())?;
    if parsed_mode.has_controller() && !cfg!(feature = "controller") {
        bail!("This `ofo-ffi` build was compiled without the `controller` feature.");
    }
    if parsed_mode.has_target() && !cfg!(feature = "target") {
        bail!("This `ofo-ffi` build was compiled without the `target` feature.");
    }
    let node = EmbeddedNode::start(Path::new(data_dir.trim()), parsed_mode).await?;
    let status = node.status();
    *node_slot()
        .lock()
        .map_err(|_| anyhow!("Node state mutex poisoned."))? = Some(node);
    Ok(status)
}

/// Stops the embedded Node, releasing microphone capture, Pairing Mode, and the data-dir lock.
pub async fn stop_node() -> Result<()> {
    let _guard = START_LOCK.lock().await;
    let node = node_slot()
        .lock()
        .map_err(|_| anyhow!("Node state mutex poisoned."))?
        .take();
    if let Some(node) = node {
        let weak = std::sync::Arc::downgrade(&node);
        node.stop();
        drop(node);
        // Wait briefly for spawned shutdown tasks to drop their Arc<EmbeddedNode> clones
        // (and release `ofod.lock`) so an immediate restart does not hit a lock conflict.
        for _ in 0..50 {
            if weak.strong_count() == 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }
    Ok(())
}

/// Returns the current Node status including short node id and 4-word African `node_id_phrase`.
pub async fn get_node_status() -> Result<NodeStatusDto> {
    Ok(current_node()?.status())
}

/// Configures the verified local voice model pack (enables microphone capture + sherpa STT).
pub async fn configure_voice_models(models_root: String) -> Result<String> {
    let node = current_node()?;
    let path = Path::new(models_root.trim());
    if !path.is_dir() {
        bail!("Voice models directory was not found.");
    }
    #[cfg(feature = "voice-sherpa")]
    {
        let path_owned = path.to_path_buf();
        tokio::task::spawn_blocking(move || node.configure_voice_models_impl(&path_owned))
            .await
            .map_err(|e| anyhow!("Voice model configuration task failed: {e}"))??;
        Ok("Voice models verified and loaded.".into())
    }
    #[cfg(not(feature = "voice-sherpa"))]
    {
        let _ = (node, path);
        bail!("Voice STT support is not enabled in this build.")
    }
}

// ---------------------------------------------------------------------------
// 2. Controller commands, confirmations & Tier 9
// ---------------------------------------------------------------------------

/// Evaluates text through `ofo_controller::IntentPipeline` and dispatches via the target path.
pub async fn submit_command_text(surface_id: String, text: String) -> Result<CommandOutcomeDto> {
    current_node()?
        .submit_command_text(surface_id.trim(), &text)
        .await
}

/// Confirms or rejects a pending confirmation using a physical tap/text channel.
pub async fn reply_confirmation(challenge_id: String, approved: bool) -> Result<CommandOutcomeDto> {
    current_node()?
        .reply_confirmation(challenge_id.trim(), approved)
        .await
}

/// Replies to a pending confirmation using voice; rejects hands-free voice on wake-word or
/// when no speaker voice is enrolled (push-to-talk remains allowed).
pub async fn reply_confirmation_voice(
    challenge_id: String,
    approved: bool,
    wake_word_triggered: bool,
    push_to_talk: bool,
) -> Result<CommandOutcomeDto> {
    current_node()?
        .reply_confirmation_voice(
            challenge_id.trim(),
            approved,
            wake_word_triggered,
            push_to_talk,
        )
        .await
}

/// Verifies a Tier 3 Standard authenticator code and immediately wipes Ofo-owned copies.
pub async fn submit_otp(challenge_id: String, code_bytes: Vec<u8>) -> Result<CommandOutcomeDto> {
    current_node()?
        .submit_otp(challenge_id.trim(), code_bytes)
        .await
}

/// Cancels an active request (hex request id) or all pending work when empty.
pub async fn cancel_active(request_id: String) -> Result<CommandOutcomeDto> {
    current_node()?.cancel_active(request_id.trim()).await
}

/// Sends a remote Tier 9 Kill (fresh local unlock required, **no OTP**).
pub async fn trigger_kill(target_node_id: String) -> Result<CommandOutcomeDto> {
    current_node()?.trigger_kill(target_node_id.trim()).await
}

/// Engages (`killed = true`, unrestricted unless `require_auth_for_local_halt != 0`) or clears
/// (`killed = false`, fresh local unlock required) the local Tier 9 Halt latch.
pub async fn set_local_kill(killed: bool) -> Result<NodeStatusDto> {
    let node = current_node()?;
    if killed {
        let out = node.trigger_local_halt_core();
        if out.fresh_unlock_required {
            bail!("{}", out.message);
        }
        Ok(node.status())
    } else {
        node.clear_kill()
    }
}

// ---------------------------------------------------------------------------
// 3. Push-to-talk voice (controller / dual only)
// ---------------------------------------------------------------------------

pub async fn voice_start(surface_id: String) -> Result<VoiceSessionDto> {
    current_node()?.voice_start(&surface_id).await
}

pub async fn voice_stop() -> Result<VoiceSessionDto> {
    current_node()?.voice_stop().await
}

pub async fn voice_cancel() -> Result<VoiceSessionDto> {
    current_node()?.voice_cancel().await
}

/// Warm "Pause Listening": blocks new captures while keeping models in RAM. Never cancels an
/// active capture. Returns the resulting `paused` state.
pub async fn voice_set_paused(paused: bool) -> Result<bool> {
    current_node()?.voice_set_paused(paused).await
}

/// Starts or stops the opt-in background wake-word (KWS) listener.
/// Returns the resulting `enabled` state.
pub async fn voice_set_wake_word(enabled: bool, wake_phrase: String) -> Result<bool> {
    current_node()?
        .voice_set_wake_word(enabled, &wake_phrase)
        .await
}

/// Public voice lifecycle stream (zero audio, zero transcripts).
pub async fn voice_subscribe_public(sink: StreamSink<VoicePublicEventDto>) -> Result<()> {
    current_node()?.voice_subscribe_public(sink).await
}

/// Ephemeral **Command receipt** stream scoped strictly to `surface_id`.
pub async fn voice_subscribe_preview(
    surface_id: String,
    sink: StreamSink<VoicePreviewDto>,
) -> Result<()> {
    current_node()?
        .voice_subscribe_preview(&surface_id, sink)
        .await
}

/// Drops the ephemeral preview subscription for `surface_id` immediately.
pub async fn voice_unsubscribe_preview(surface_id: String) -> Result<()> {
    current_node()?.voice_unsubscribe_preview(&surface_id).await
}

// ---------------------------------------------------------------------------
// 4. Local controller profiles (`controller.db`)
// ---------------------------------------------------------------------------

pub async fn list_profiles() -> Result<Vec<ProfileDto>> {
    current_node()?.list_profiles()
}

pub async fn upsert_profile(id: String, name: String, role: String) -> Result<ProfileDto> {
    current_node()?.upsert_profile(&id, &name, &role)
}

pub async fn select_profile(id: String) -> Result<ProfileDto> {
    current_node()?.select_profile(id.trim())
}

pub async fn delete_profile(id: String) -> Result<Vec<ProfileDto>> {
    current_node()?.delete_profile(id.trim())
}

// ---------------------------------------------------------------------------
// 5. Peers, pairing, policy & audit
// ---------------------------------------------------------------------------

pub async fn list_peers() -> Result<Vec<PeerDto>> {
    current_node()?.list_peers()
}

/// Starts pairing. With empty `addr`/`qrPayload` (target/dual role), opens a 90 s single-flight
/// Pairing Mode. With `addr` or `qrPayload` (controller/dual role), initiates Controller pairing.
pub async fn pair_start(
    pattern: String,
    peer_name: String,
    addr: String,
    qr_payload: String,
) -> Result<PairingStartDto> {
    current_node()?
        .pair_start(&pattern, &peer_name, &addr, &qr_payload)
        .await
}

pub async fn pair_status() -> Result<PairingStatusDto> {
    Ok(current_node()?.pair_status())
}

pub async fn pair_confirm(accepted: bool) -> Result<PairingStatusDto> {
    current_node()?.pair_confirm(accepted)
}

pub async fn pair_cancel() -> Result<PairingStatusDto> {
    current_node()?.pair_cancel()
}

pub struct PeerProbeResultDto {
    pub node_id: String,
    pub reachable: bool,
    pub last_seen_unix_ms: u64,
}

pub async fn probe_peers() -> Result<Vec<PeerProbeResultDto>> {
    current_node()?.probe_peers().await
}

pub async fn revoke_peer(node_id: String) -> Result<Vec<PeerDto>> {
    current_node()?.revoke_peer(&node_id)
}

pub async fn rename_peer(node_id: String, name: String) -> Result<Vec<PeerDto>> {
    current_node()?.rename_peer(&node_id, &name)
}

pub async fn set_active_target(node_id: String) -> Result<NodeStatusDto> {
    current_node()?.set_active_target(&node_id)
}

/// A user-tunable value and its allowed range.
pub struct SettingDto {
    pub name: String,
    pub value: u32,
    pub min: u32,
    pub max: u32,
    pub default_value: u32,
}

pub async fn get_settings() -> Result<Vec<SettingDto>> {
    Ok(current_node()?.settings())
}

pub async fn set_setting(name: String, value: u32) -> Result<Vec<SettingDto>> {
    current_node()?.set_setting(&name, value)
}

/// Reads the current discovery visibility (`discoverable` or `hidden`).
pub async fn get_visibility() -> Result<String> {
    current_node()?.get_visibility()
}

pub async fn set_visibility(visibility: String) -> Result<NodeStatusDto> {
    current_node()?.set_visibility(&visibility)
}

/// Queries a paired Target peer over `Noise_IK` for ONLY this Controller's own grants.
pub async fn query_peer_grants(node_id: String) -> Result<Vec<GrantEntryDto>> {
    current_node()?.query_peer_grants(&node_id).await
}

/// Lists all built-in capabilities from `ofo-catalog` (single source of truth).
pub async fn list_capabilities() -> Result<Vec<CapabilityDto>> {
    Ok(ofo_catalog::BUILTIN_CAPABILITIES
        .iter()
        .map(|cap| {
            let tier_label = match cap.tier {
                ofo_catalog::Tier::Read => "Read",
                ofo_catalog::Tier::Reversible => "Reversible",
                ofo_catalog::Tier::Disruptive => "Disruptive",
                ofo_catalog::Tier::Destructive => "Destructive",
                ofo_catalog::Tier::Privileged => "Privileged",
                ofo_catalog::Tier::Kill => "Kill",
            };
            CapabilityDto {
                id: cap.id.to_owned(),
                summary: cap.summary.to_owned(),
                consequence: cap.consequence.map(str::to_owned),
                tier: cap.tier.as_u8(),
                tier_label: tier_label.to_owned(),
                minimum_grant: libofo_node::GrantPolicy::minimum_for_tier(cap.tier)
                    .as_str()
                    .to_owned(),
                utterance_templates: cap
                    .utterance_templates
                    .iter()
                    .map(|t| (*t).to_owned())
                    .collect(),
            }
        })
        .collect())
}

pub async fn list_grants() -> Result<Vec<GrantEntryDto>> {
    current_node()?.list_grants()
}

pub async fn set_grant(
    controller_id: String,
    capability: String,
    grant: String,
    label: Option<String>,
) -> Result<GrantEntryDto> {
    current_node()?.set_grant(
        &controller_id,
        capability.trim(),
        grant.trim(),
        label.as_deref().unwrap_or(""),
    )
}

/// Enrolls a Tier 3 Standard authenticator secret (never Tier 4 Elevated).
pub async fn enroll_otp(controller_node_id: String) -> Result<OtpEnrollmentDto> {
    current_node()?.enroll_otp(&controller_node_id)
}

pub async fn list_audit(cursor: u64, limit: u32) -> Result<AuditPageDto> {
    current_node()?.list_audit(cursor, limit)
}

pub async fn verify_audit_chain() -> Result<AuditIntegrityDto> {
    Ok(current_node()?.verify_audit_chain())
}

pub async fn export_audit_log() -> Result<AuditExportDto> {
    current_node()?.export_audit_log()
}

/// Archives a failed `audit.db` (never deletes evidence), starts a fresh signed hash chain,
/// and records `audit.chain_rotated`. Requires fresh local authentication.
pub async fn rotate_audit_after_failure() -> Result<String> {
    current_node()?.rotate_audit_after_failure().await
}

// ---------------------------------------------------------------------------
// 6. OS unlock boundary & discovery injection
// ---------------------------------------------------------------------------

/// Starts native OS unlock by rotating and returning a one-time challenge (lowercase hex)
/// for Android Keystore `BiometricPrompt.CryptoObject` / iOS Keychain `LAContext` wrapping.
pub async fn local_auth_begin() -> Result<String> {
    current_node()?.local_auth_begin()
}

pub async fn local_auth_status() -> Result<LocalAuthStatusDto> {
    Ok(current_node()?.local_auth_status())
}

pub async fn local_auth_lock() -> Result<()> {
    current_node()?.local_auth_lock()
}

/// Injects a `_ofo._tcp` endpoint discovered by native Swift `NWBrowser` into
/// `WarmDiscoveryCache` (iOS has no multicast entitlement dependency).
pub async fn inject_discovered_endpoint(
    addr: String,
    ephemeral_label: String,
    pairing_open: bool,
) -> Result<()> {
    current_node()?.inject_discovered_endpoint(&addr, &ephemeral_label, pairing_open)
}

/// Returns discovered `_ofo._tcp` endpoints formatted as `"addr|label|open|closed"`.
pub async fn list_discovered_endpoints() -> Result<Vec<String>> {
    current_node()?.list_discovered_endpoints()
}
