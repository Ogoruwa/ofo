//! Target policy engine, sleep-counting runtime stores, process-tree executor,
//! and Linux user-session Capability adapters.

pub mod adapters;
pub mod clock;
pub mod engine;
pub mod otp;
pub mod policy;
pub mod process;
pub mod stores;

pub use adapters::{
    AdapterFailure, AdapterRegistry, AudioMediaHook, DeviceRingHook, ElevatedExecutor,
    ExecutionContext, SystemPaths,
};
pub use clock::{
    BoottimeClock, CONFIRMATION_TTL_MS, Clock, FILE_REF_TTL_MS, FRESHNESS_TOKEN_TTL_MS,
    MAX_PENDING_CONFIRMATIONS_PER_CONTROLLER, ManualClock, boottime_now_ms,
};
pub use engine::{TargetEngine, TargetResponse};
pub use otp::{
    OtpEnrollment, SecretEnvelope, SecretStore, TOTP_DIGITS, TOTP_PERIOD_SECS, current_unix_secs,
    totp_code_sha1, verify_totp_code,
};
pub use policy::{
    AllowlistConfig, AppEntry, ControllerGrant, DefaultPolkitChecker, FolderEntry, NetCheckEntry,
    NodeId, OtpError, OtpVerifier, PolicyDecision, PolkitPowerChecker, RejectAllOtpVerifier,
    ServiceEntry, StaticPolkitChecker, TargetPolicy,
};
pub use process::{
    CommandSpec, ProcessBackend, ProcessError, ProcessExecutor, ProcessOutcome, ProcessStatus,
};
pub use stores::{
    ConfirmationError, ConfirmationStore, DedupState, DedupStore, FileIdentity, FileRefEntry,
    FileRefError, FileRefStore, FreshnessTokenStore, PendingConfirmation, PendingStep, random_16,
};
