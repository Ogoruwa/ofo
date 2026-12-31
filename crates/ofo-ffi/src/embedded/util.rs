//! Small internal helpers shared by the embedded runtime modules.

use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) use libofo_node::peer_label_or_short;
use libofo_node::{HeardDispatchedPreview, StoredAuditEntry, VoiceControlEvent};
use ofo_catalog::Tier;
use ofo_controller::ResolvedCommand;
use ofo_voice::VoiceLifecycleEvent;

use crate::api::{
    AuditEntryDto, CommandOutcomeDto, PairingStatusDto, VoicePreviewDto, VoicePublicEventDto,
};

pub(crate) fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

pub(crate) fn empty_pairing_status(message: &str) -> PairingStatusDto {
    PairingStatusDto {
        active: false,
        role: None,
        pattern: None,
        remaining_ms: 0,
        pending_sas: false,
        peer_display_id: None,
        sas_code: None,
        last_peer_display_id: None,
        last_error: None,
        message: message.to_owned(),
    }
}

pub(crate) fn cancelled_outcome(surface_id: &str, target_label: &str) -> CommandOutcomeDto {
    CommandOutcomeDto {
        status: "cancelled".into(),
        message: "Cancelled.".into(),
        surface_id: surface_id.to_owned(),
        request_id: None,
        capability: None,
        target_label: Some(target_label.to_owned()),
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

pub(crate) fn unlock_required_message(resolved: &ResolvedCommand) -> String {
    let action = ofo_controller::human_action_noun(resolved.capability, &resolved.args);
    let label = resolved.target.display_label();
    match resolved.tier {
        Tier::Destructive | Tier::Privileged => {
            format!("Unlock this device to continue: {action} on {label}.")
        }
        Tier::Kill => format!("Unlock this device to stop remote control on {label}."),
        _ => format!("Unlock this device to continue: {action} on {label}."),
    }
}

pub(crate) fn audit_entry_dto(entry: StoredAuditEntry) -> AuditEntryDto {
    AuditEntryDto {
        seq: entry.seq,
        actor_node_id: hex::encode(entry.actor_node_id),
        capability: entry.capability,
        status_code: entry.status_code,
        payload_digest: hex::encode(entry.payload_digest),
        prev_hash: hex::encode(entry.prev_hash),
        entry_hash: hex::encode(entry.entry_hash),
        recorded_at_boottime_ms: entry.recorded_at_boottime_ms,
        recorded_at_unix_ms: entry.recorded_at_unix_ms,
        actor_mode: entry.actor_mode,
    }
}

pub(crate) fn voice_public_event_dto(event: VoiceControlEvent) -> VoicePublicEventDto {
    match event {
        VoiceControlEvent::MicActive { active } => VoicePublicEventDto {
            kind: "mic_active".into(),
            active: Some(active),
            target_tier: None,
            hypothesis_count: None,
            vad_ms: None,
            stt_ms: None,
            total_ms: None,
            succeeded: None,
        },
        VoiceControlEvent::Standby { paused } => VoicePublicEventDto {
            kind: "standby".into(),
            active: Some(paused),
            target_tier: None,
            hypothesis_count: None,
            vad_ms: None,
            stt_ms: None,
            total_ms: None,
            succeeded: None,
        },
        VoiceControlEvent::TimedOut => VoicePublicEventDto {
            kind: "timed_out".into(),
            active: None,
            target_tier: None,
            hypothesis_count: None,
            vad_ms: None,
            stt_ms: None,
            total_ms: None,
            succeeded: Some(false),
        },
        VoiceControlEvent::Lifecycle(lifecycle) => match lifecycle {
            VoiceLifecycleEvent::WakeDetected => VoicePublicEventDto {
                kind: "wake_detected".into(),
                active: None,
                target_tier: None,
                hypothesis_count: None,
                vad_ms: None,
                stt_ms: None,
                total_ms: None,
                succeeded: None,
            },
            VoiceLifecycleEvent::ListeningStarted => VoicePublicEventDto {
                kind: "listening_started".into(),
                active: None,
                target_tier: None,
                hypothesis_count: None,
                vad_ms: None,
                stt_ms: None,
                total_ms: None,
                succeeded: None,
            },
            VoiceLifecycleEvent::ListeningEnded { timing } => VoicePublicEventDto {
                kind: "listening_ended".into(),
                active: None,
                target_tier: None,
                hypothesis_count: None,
                vad_ms: Some(timing.vad_ms),
                stt_ms: Some(timing.stt_ms),
                total_ms: None,
                succeeded: None,
            },
            VoiceLifecycleEvent::Parsed {
                hypothesis_count, ..
            } => VoicePublicEventDto {
                kind: "parsed".into(),
                active: None,
                target_tier: None,
                hypothesis_count: Some(u32::try_from(hypothesis_count).unwrap_or(u32::MAX)),
                vad_ms: None,
                stt_ms: None,
                total_ms: None,
                succeeded: None,
            },
            VoiceLifecycleEvent::Dispatched { target_tier } => VoicePublicEventDto {
                kind: "dispatched".into(),
                active: None,
                target_tier: Some(u32::from(target_tier.as_u8())),
                hypothesis_count: None,
                vad_ms: None,
                stt_ms: None,
                total_ms: None,
                succeeded: None,
            },
            VoiceLifecycleEvent::Completed { timing, succeeded } => VoicePublicEventDto {
                kind: "completed".into(),
                active: None,
                target_tier: None,
                hypothesis_count: None,
                vad_ms: Some(timing.vad_ms),
                stt_ms: Some(timing.stt_ms),
                total_ms: Some(timing.total_ms()),
                succeeded: Some(succeeded),
            },
        },
    }
}

pub(crate) fn voice_preview_dto(preview: HeardDispatchedPreview) -> VoicePreviewDto {
    VoicePreviewDto {
        surface_id: preview.surface_id,
        heard_text: preview.heard_text,
        dispatched_message: preview.dispatched_message,
        confidence: preview.confidence,
        hypothesis_gate: preview.hypothesis_gate.map(|g| format!("{g:?}")),
        speaker_gate: preview.speaker_gate.map(|g| format!("{g:?}")),
        challenge_id: preview.challenge_id,
        otp_required: preview.otp_required,
        tier: preview.tier,
    }
}
