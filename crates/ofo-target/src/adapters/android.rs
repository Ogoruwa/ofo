//! Android Capability adapters (Rust-only subset).
//!
//! Capabilities that require Android SDK / Kotlin framework bridges (notifications, ringtone,
//! audio/media controls, brightness, lock, app launch/close, scoped-storage trash, power) fail
//! closed with `UnknownCapability` here until wired through a native platform bridge.
//!
//! `device.battery` reads `/sys/class/power_supply` directly and fails closed with `Denied` if
//! SELinux blocks the unprivileged app UID from reading sysfs. `device.status` stats the app's
//! configured `data_dir` (never hardcoded `/data`, which may be denied by Android permissions).

use std::time::Duration;

use ofo_catalog::{CapabilityDef, CapabilityId};
use ofo_proto::pb;

use super::{AdapterFailure, AdapterRegistry, ExecutionContext};

/// Capabilities implemented by the Rust-only Android adapter.
/// `control.kill` is handled universally in `TargetEngine`.
pub(crate) const fn is_implemented(cap_id: CapabilityId) -> bool {
    matches!(
        cap_id,
        CapabilityId::AudioMute
            | CapabilityId::AudioVolumeSet
            | CapabilityId::AudioVolumeStep
            | CapabilityId::DeviceBattery
            | CapabilityId::DeviceRing
            | CapabilityId::DeviceStatus
            | CapabilityId::MediaNext
            | CapabilityId::MediaPause
            | CapabilityId::MediaPrevious
            | CapabilityId::MediaResume
            | CapabilityId::NetCheck
            | CapabilityId::FilesSearch
            | CapabilityId::FilesDelete
            | CapabilityId::AppList
    )
}

pub(crate) async fn execute_platform_step(
    registry: &AdapterRegistry,
    def: &'static CapabilityDef,
    args: &[pb::Arg],
    timeout: Duration,
    ctx: ExecutionContext<'_>,
) -> Result<pb::Result, AdapterFailure> {
    match def.cap_id {
        CapabilityId::AudioMute
        | CapabilityId::AudioVolumeSet
        | CapabilityId::AudioVolumeStep
        | CapabilityId::MediaNext
        | CapabilityId::MediaPause
        | CapabilityId::MediaPrevious
        | CapabilityId::MediaResume => {
            registry
                .run_audio_media_via_hook(def.cap_id, args, &ctx)
                .await
        }
        CapabilityId::DeviceBattery => registry.run_device_battery(&ctx),
        CapabilityId::DeviceRing => registry.run_device_ring_via_hook(args, &ctx).await,
        CapabilityId::DeviceStatus => Ok(registry.run_device_status(&ctx)),
        CapabilityId::NetCheck => registry.run_net_check(args, timeout, &ctx).await,
        CapabilityId::FilesSearch => registry.run_files_search(args, &ctx),
        CapabilityId::FilesDelete => registry.run_files_delete(args, &ctx),
        CapabilityId::AppList => Ok(registry.run_app_list(&ctx)),
        CapabilityId::ControlKill | CapabilityId::PkgInstall | CapabilityId::ServiceRestart => {
            Err(AdapterFailure::new(
                pb::ErrorCode::Denied,
                "This action cannot run through user-session adapters.",
            ))
        }
        _ => Err(AdapterFailure::new(
            pb::ErrorCode::UnknownCapability,
            format!(
                "{} is not supported in the Rust-only Android adapter.",
                def.id
            ),
        )),
    }
}
