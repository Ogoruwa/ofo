//! Windows Capability adapters (not yet implemented; fails closed).

use std::time::Duration;

use ofo_catalog::{CapabilityDef, CapabilityId};
use ofo_proto::pb;

use super::{AdapterFailure, AdapterRegistry, ExecutionContext};

/// Capabilities implemented by the Windows adapter (`control.kill` is handled in `TargetEngine`).
pub(crate) const fn is_implemented(_cap_id: CapabilityId) -> bool {
    false
}

pub(crate) async fn execute_platform_step(
    _registry: &AdapterRegistry,
    def: &'static CapabilityDef,
    _args: &[pb::Arg],
    _timeout: Duration,
    _ctx: ExecutionContext<'_>,
) -> Result<pb::Result, AdapterFailure> {
    Err(AdapterFailure::new(
        pb::ErrorCode::UnknownCapability,
        format!("{} is not yet implemented on Windows.", def.id),
    ))
}
