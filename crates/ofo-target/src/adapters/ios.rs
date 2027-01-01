//! iOS Capability adapters (not yet implemented; fails closed).

use std::time::Duration;

use ofo_catalog::{CapabilityDef, CapabilityId};
use ofo_proto::pb;

use super::{AdapterFailure, AdapterRegistry, ExecutionContext};

/// Capabilities implemented by the iOS adapter (`control.kill` is handled in `TargetEngine`).
pub(crate) const fn is_implemented(cap_id: CapabilityId) -> bool {
    matches!(cap_id, CapabilityId::DeviceRing)
}

pub(crate) async fn execute_platform_step(
    registry: &AdapterRegistry,
    def: &'static CapabilityDef,
    args: &[pb::Arg],
    _timeout: Duration,
    ctx: ExecutionContext<'_>,
) -> Result<pb::Result, AdapterFailure> {
    match def.cap_id {
        CapabilityId::DeviceRing => registry.run_device_ring_via_hook(args, &ctx).await,
        _ => Err(AdapterFailure::new(
            pb::ErrorCode::UnknownCapability,
            format!("{} is not yet implemented on iOS.", def.id),
        )),
    }
}
