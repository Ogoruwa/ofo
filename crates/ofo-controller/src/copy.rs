//! Measured Authority user-facing copy formatters.
//!
//! All user-facing strings use plain, natural English without emojis, chatty filler,
//! raw capability IDs, or machine struct dumps.

use ofo_catalog::{ApprovalKind, CapabilityId};

use crate::args::{OwnedArg, find_bool_arg, find_int_arg, find_str_arg};

/// Reason a Target or local security gate refused a Command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefusalReason {
    /// Target policy denied the requested operation for this Controller.
    PolicyDenied { action_description: String },
    /// Enrolled speaker verification did not match.
    SpeakerMismatch,
    /// Tier 2 confirmation was attempted by voice without an eligible voice verification state.
    NonVoiceConfirmRequired,
    /// Supplied Tier 3/4 authenticator OTP was invalid.
    InvalidOtp,
    /// OTP verification is locked out due to repeated failures.
    LockedOut { retry_after_minutes: Option<u32> },
    /// Session freshness token expired (never auto-retried).
    StaleToken,
    /// Pending confirmation or OTP challenge expired.
    ChallengeExpired,
    /// Target is currently halted under Tier 9 Kill.
    TargetKilled,
    /// Another exclusive mutating Action is already running on the Target.
    Busy,
    /// Target is configured as controller-only.
    ControllerOnlyTarget,
    /// Local device is configured as controller-only and no remote Target was given.
    ControllerOnlyLocal,
    /// Other explicit refusal reason.
    Custom(String),
}

/// Kind of halt reported to the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HaltKind {
    /// User cancelled an active Command (`cancel`).
    Cancelled,
    /// Tier 9 Kill (`control.kill`) halted remote control.
    Killed {
        /// Number of non-interruptible Actions (such as `pkg.install`) still finishing.
        pending_non_interruptible: usize,
    },
}

/// Category of network/transport failure kept distinct from refusals and halts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkFailureKind {
    MissingLocalNetworkPermission,
    ConnectionRefused,
    FirewallOrIsolationBlocked,
    TimedOut,
    HandshakeDesync,
}

/// Formats a Measured Authority confirmation or OTP prompt for a Capability and Target.
pub fn format_confirmation(cap: CapabilityId, args: &[OwnedArg], target_label: &str) -> String {
    let def = cap.def();
    let question = match cap {
        CapabilityId::PowerShutdown => format!("Shut down {target_label}?"),
        CapabilityId::PowerRestart => format!("Restart {target_label}?"),
        CapabilityId::PowerSuspend => format!("Suspend {target_label}?"),
        CapabilityId::AppClose => {
            if let Some(app) = find_str_arg(args, "app_id") {
                format!("Close {app} on {target_label}?")
            } else {
                format!("Close that application on {target_label}?")
            }
        }
        CapabilityId::FilesTrash => {
            if let Some(label) = find_str_arg(args, "file_name") {
                format!("Move {label} to Trash on {target_label}?")
            } else {
                format!("Move the selected file to Trash on {target_label}?")
            }
        }
        CapabilityId::FilesDelete => {
            if let Some(label) = find_str_arg(args, "file_name") {
                format!("Permanently delete {label} on {target_label}?")
            } else {
                format!("Permanently delete the selected file on {target_label}?")
            }
        }
        CapabilityId::PkgInstall => {
            if let Some(pkg) = find_str_arg(args, "package_id") {
                format!("Install package {pkg} on {target_label}?")
            } else {
                format!("Install that package on {target_label}?")
            }
        }
        CapabilityId::ServiceRestart => {
            if let Some(svc) = find_str_arg(args, "service_id") {
                format!("Restart service {svc} on {target_label}?")
            } else {
                format!("Restart that service on {target_label}?")
            }
        }
        CapabilityId::ControlKill => format!("Stop remote control on {target_label}?"),
        _ => format!("Run {} on {target_label}?", human_action_noun(cap, args)),
    };

    match def.tier.approval_kind() {
        ApprovalKind::StandardOtp => format!("{question} Enter your Standard authenticator code."),
        ApprovalKind::ElevatedOtp => match def.consequence {
            Some(c) => format!("{question} {c} Enter your Elevated authenticator code."),
            None => format!("{question} Enter your Elevated authenticator code."),
        },
        ApprovalKind::ControllerConfirm | ApprovalKind::KillPermission | ApprovalKind::None => {
            match def.consequence {
                Some(c) => format!("{question} {c}"),
                None => question,
            }
        }
    }
}

/// Formats a concise Measured Authority confirmation for routine or completed Actions.
pub fn format_success(cap: CapabilityId, args: &[OwnedArg], target_label: &str) -> String {
    match cap {
        CapabilityId::AudioMute => {
            let muted = find_bool_arg(args, "muted").unwrap_or(true);
            if muted {
                format!("Muted {target_label}.")
            } else {
                format!("Unmuted {target_label}.")
            }
        }
        CapabilityId::AudioVolumeSet => match find_int_arg(args, "percent") {
            Some(p) => format!("Set volume to {p}% on {target_label}."),
            None => format!("Updated volume on {target_label}."),
        },
        CapabilityId::AudioVolumeStep => match find_int_arg(args, "delta") {
            Some(d) if d >= 0 => format!("Raised volume on {target_label}."),
            Some(_) => format!("Lowered volume on {target_label}."),
            None => format!("Adjusted volume on {target_label}."),
        },
        CapabilityId::DisplayBrightnessSet => match find_int_arg(args, "percent") {
            Some(p) => format!("Set brightness to {p}% on {target_label}."),
            None => format!("Updated brightness on {target_label}."),
        },
        CapabilityId::AppLaunch => match find_str_arg(args, "app_id") {
            Some(app) => format!("Opened {app} on {target_label}."),
            None => format!("Opened application on {target_label}."),
        },
        CapabilityId::AppClose => match find_str_arg(args, "app_id") {
            Some(app) => format!("Closed {app} on {target_label}."),
            None => format!("Closed application on {target_label}."),
        },
        CapabilityId::AppList => format!("Listed apps on {target_label}."),
        CapabilityId::DeviceBattery => format!("Checked battery on {target_label}."),
        CapabilityId::DeviceRing => format!("Ringing {target_label}."),
        CapabilityId::DeviceStatus => format!("Checked status on {target_label}."),
        CapabilityId::FilesSearch => match find_str_arg(args, "query") {
            Some(q) => format!("Searched files for {q} on {target_label}."),
            None => format!("Searched files on {target_label}."),
        },
        CapabilityId::FilesTrash => format!("Moved file to Trash on {target_label}."),
        CapabilityId::FilesDelete => format!("Permanently deleted file on {target_label}."),
        CapabilityId::MediaNext => format!("Skipped to next track on {target_label}."),
        CapabilityId::MediaPause => format!("Paused playback on {target_label}."),
        CapabilityId::MediaPrevious => format!("Returned to previous track on {target_label}."),
        CapabilityId::MediaResume => format!("Resumed playback on {target_label}."),
        CapabilityId::NetCheck => match find_str_arg(args, "check_id") {
            Some(id) => format!("Checked network {id} on {target_label}."),
            None => format!("Checked network on {target_label}."),
        },
        CapabilityId::NotifyShow => format!("Sent notification to {target_label}."),
        CapabilityId::PkgInstall => match find_str_arg(args, "package_id") {
            Some(pkg) => format!("Installed {pkg} on {target_label}."),
            None => format!("Installed package on {target_label}."),
        },
        CapabilityId::PowerRestart => format!("Restarting {target_label}."),
        CapabilityId::PowerShutdown => format!("Shutting down {target_label}."),
        CapabilityId::PowerSuspend => format!("Suspending {target_label}."),
        CapabilityId::ServiceRestart => match find_str_arg(args, "service_id") {
            Some(svc) => format!("Restarted {svc} on {target_label}."),
            None => format!("Restarted service on {target_label}."),
        },
        CapabilityId::ServiceStatus => match find_str_arg(args, "service_id") {
            Some(svc) => format!("Checked {svc} on {target_label}."),
            None => format!("Checked service on {target_label}."),
        },
        CapabilityId::SessionLock => format!("Locked {target_label}."),
        CapabilityId::ControlKill => format!("Stopped remote control on {target_label}."),
    }
}

/// Formats a plain-English refusal explaining what was refused and why.
pub fn format_refusal(target_label: &str, reason: &RefusalReason) -> String {
    match reason {
        RefusalReason::PolicyDenied { action_description } => {
            format!(
                "{target_label} refused: {action_description} is not allowed for this controller."
            )
        }
        RefusalReason::SpeakerMismatch => {
            "Voice did not match the enrolled speaker; command refused.".to_owned()
        }
        RefusalReason::NonVoiceConfirmRequired => {
            "Confirmation requires a tap or typed reply, not voice alone.".to_owned()
        }
        RefusalReason::InvalidOtp => {
            format!("{target_label} refused: authenticator code is invalid.")
        }
        RefusalReason::LockedOut {
            retry_after_minutes: Some(mins),
        } => {
            format!(
                "{target_label} refused: too many failed authenticator attempts. Try again in {mins} minutes."
            )
        }
        RefusalReason::LockedOut {
            retry_after_minutes: None,
        } => {
            format!(
                "{target_label} refused: authenticator verification is locked out until unlocked locally on {target_label}."
            )
        }
        RefusalReason::StaleToken => {
            format!(
                "{target_label} refused: session freshness token expired. Send the command again."
            )
        }
        RefusalReason::ChallengeExpired => {
            format!("{target_label} refused: confirmation request expired.")
        }
        RefusalReason::TargetKilled => {
            format!(
                "{target_label} refused: remote control is currently disabled on {target_label}."
            )
        }
        RefusalReason::Busy => {
            format!("{target_label} refused: another mutating action is already in progress.")
        }
        RefusalReason::ControllerOnlyTarget => {
            format!(
                "{target_label} cannot run commands because it is configured as controller-only."
            )
        }
        RefusalReason::ControllerOnlyLocal => {
            "This device is configured as controller-only. Name a paired target device.".to_owned()
        }
        RefusalReason::Custom(msg) => {
            let trimmed = msg.trim().trim_end_matches('.');
            format!("{target_label} refused: {trimmed}.")
        }
    }
}

/// Formats a plain-English halt message, noting any non-interruptible background work.
pub fn format_halt(target_label: &str, kind: HaltKind) -> String {
    match kind {
        HaltKind::Cancelled => format!("Cancelled active action on {target_label}."),
        HaltKind::Killed {
            pending_non_interruptible: 0,
        } => format!("Remote control stopped on {target_label}."),
        HaltKind::Killed {
            pending_non_interruptible: 1,
        } => format!(
            "Remote control stopped on {target_label}. A package install is finishing in the background."
        ),
        HaltKind::Killed {
            pending_non_interruptible,
        } => format!(
            "Remote control stopped on {target_label}. {pending_non_interruptible} non-interruptible actions are finishing in the background."
        ),
    }
}

/// Formats a distinct connection/network failure message per Measured Authority rules.
pub fn format_network_failure(target_label: &str, kind: NetworkFailureKind) -> String {
    match kind {
        NetworkFailureKind::MissingLocalNetworkPermission => {
            format!(
                "Cannot reach {target_label}: local network permission is disabled on this device."
            )
        }
        NetworkFailureKind::ConnectionRefused => {
            format!("{target_label} is reachable, but Ofo is not running on it.")
        }
        NetworkFailureKind::FirewallOrIsolationBlocked => {
            format!(
                "Cannot reach {target_label}: a firewall or Wi-Fi client isolation may be blocking traffic."
            )
        }
        NetworkFailureKind::TimedOut => {
            format!("Connection to {target_label} timed out.")
        }
        NetworkFailureKind::HandshakeDesync => {
            format!(
                "Connection to {target_label} failed authentication; re-pairing may be required."
            )
        }
    }
}

/// Returns a short, plain-English verb phrase describing a Capability without leaking raw IDs.
pub fn human_action_noun(cap: CapabilityId, args: &[OwnedArg]) -> String {
    match cap {
        CapabilityId::AppClose => match find_str_arg(args, "app_id") {
            Some(app) => format!("close {app}"),
            None => "close application".to_owned(),
        },
        CapabilityId::AppLaunch => match find_str_arg(args, "app_id") {
            Some(app) => format!("open {app}"),
            None => "open application".to_owned(),
        },
        CapabilityId::AppList => "list apps".to_owned(),
        CapabilityId::AudioMute => {
            if find_bool_arg(args, "muted") == Some(false) {
                "unmute audio".to_owned()
            } else {
                "mute audio".to_owned()
            }
        }
        CapabilityId::AudioVolumeSet => "set volume".to_owned(),
        CapabilityId::AudioVolumeStep => "adjust volume".to_owned(),
        CapabilityId::ControlKill => "stop remote control".to_owned(),
        CapabilityId::DeviceBattery => "check battery".to_owned(),
        CapabilityId::DeviceRing => "ring device".to_owned(),
        CapabilityId::DeviceStatus => "check device status".to_owned(),
        CapabilityId::DisplayBrightnessSet => "set brightness".to_owned(),
        CapabilityId::FilesDelete => "permanent delete".to_owned(),
        CapabilityId::FilesSearch => "search files".to_owned(),
        CapabilityId::FilesTrash => "move file to trash".to_owned(),
        CapabilityId::MediaNext => "skip to next track".to_owned(),
        CapabilityId::MediaPause => "pause playback".to_owned(),
        CapabilityId::MediaPrevious => "return to previous track".to_owned(),
        CapabilityId::MediaResume => "resume playback".to_owned(),
        CapabilityId::NetCheck => "check network".to_owned(),
        CapabilityId::NotifyShow => "show notification".to_owned(),
        CapabilityId::PkgInstall => match find_str_arg(args, "package_id") {
            Some(pkg) => format!("install package {pkg}"),
            None => "install package".to_owned(),
        },
        CapabilityId::PowerRestart => "restart device".to_owned(),
        CapabilityId::PowerShutdown => "shut down device".to_owned(),
        CapabilityId::PowerSuspend => "suspend device".to_owned(),
        CapabilityId::ServiceRestart => match find_str_arg(args, "service_id") {
            Some(svc) => format!("restart service {svc}"),
            None => "restart service".to_owned(),
        },
        CapabilityId::ServiceStatus => "check service status".to_owned(),
        CapabilityId::SessionLock => "lock screen".to_owned(),
    }
}

/// Returns a short, plain-English past-tense verb phrase describing a completed Capability
/// without repeating the Target's name, ID, or identifier (the Command receipt's Target label
/// already supplies it).
pub fn human_action_done(cap: CapabilityId, args: &[OwnedArg]) -> String {
    match cap {
        CapabilityId::AppClose => match find_str_arg(args, "app_id") {
            Some(app) => format!("closed {app}"),
            None => "closed application".to_owned(),
        },
        CapabilityId::AppLaunch => match find_str_arg(args, "app_id") {
            Some(app) => format!("opened {app}"),
            None => "opened application".to_owned(),
        },
        CapabilityId::AppList => "listed apps".to_owned(),
        CapabilityId::AudioMute => {
            if find_bool_arg(args, "muted") == Some(false) {
                "unmuted audio".to_owned()
            } else {
                "muted audio".to_owned()
            }
        }
        CapabilityId::AudioVolumeSet => match find_int_arg(args, "percent") {
            Some(p) => format!("set volume to {p}%"),
            None => "updated volume".to_owned(),
        },
        CapabilityId::AudioVolumeStep => match find_int_arg(args, "delta") {
            Some(d) if d >= 0 => "raised volume".to_owned(),
            Some(_) => "lowered volume".to_owned(),
            None => "adjusted volume".to_owned(),
        },
        CapabilityId::ControlKill => "stopped remote control".to_owned(),
        CapabilityId::DeviceBattery => "checked battery".to_owned(),
        CapabilityId::DeviceRing => "rang device".to_owned(),
        CapabilityId::DeviceStatus => "checked device status".to_owned(),
        CapabilityId::DisplayBrightnessSet => match find_int_arg(args, "percent") {
            Some(p) => format!("set brightness to {p}%"),
            None => "updated brightness".to_owned(),
        },
        CapabilityId::FilesDelete => "deleted file".to_owned(),
        CapabilityId::FilesSearch => match find_str_arg(args, "query") {
            Some(q) => format!("searched files for {q}"),
            None => "searched files".to_owned(),
        },
        CapabilityId::FilesTrash => "moved file to trash".to_owned(),
        CapabilityId::MediaNext => "skipped to next track".to_owned(),
        CapabilityId::MediaPause => "paused playback".to_owned(),
        CapabilityId::MediaPrevious => "returned to previous track".to_owned(),
        CapabilityId::MediaResume => "resumed playback".to_owned(),
        CapabilityId::NetCheck => "checked network".to_owned(),
        CapabilityId::NotifyShow => "sent notification".to_owned(),
        CapabilityId::PkgInstall => match find_str_arg(args, "package_id") {
            Some(pkg) => format!("installed package {pkg}"),
            None => "installed package".to_owned(),
        },
        CapabilityId::PowerRestart => "restarted device".to_owned(),
        CapabilityId::PowerShutdown => "shut down device".to_owned(),
        CapabilityId::PowerSuspend => "suspended device".to_owned(),
        CapabilityId::ServiceRestart => match find_str_arg(args, "service_id") {
            Some(svc) => format!("restarted service {svc}"),
            None => "restarted service".to_owned(),
        },
        CapabilityId::ServiceStatus => "checked service status".to_owned(),
        CapabilityId::SessionLock => "locked screen".to_owned(),
    }
}
