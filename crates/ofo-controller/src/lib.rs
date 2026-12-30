//! Controller-side Peer directory, per-surface `InteractionSession`,
//! unshadowable priority intent pipeline, trigger linter, and Measured Authority copy.

pub mod args;
pub mod copy;
pub mod directory;
pub mod linter;
pub mod pipeline;
pub mod session;

pub use args::{
    OwnedArg, OwnedArgValue, find_bool_arg, find_int_arg, find_str_arg, validate_owned_args,
};
pub use copy::{
    HaltKind, NetworkFailureKind, RefusalReason, format_confirmation, format_halt,
    format_network_failure, format_refusal, format_success, human_action_done, human_action_noun,
};
pub use directory::{PeerDirectory, PeerInfo, ResolvedNode, TargetError, TargetRef};
pub use linter::{
    LintSeverity, LintWarning, LintWarningKind, TriggerKind, TriggerLintReport, count_syllables,
    lint_trigger_phrase, phonetic_key,
};
pub use pipeline::{
    CandidateTrace, ClarificationReason, IntentPipeline, PipelineInput, PipelineOutcome,
    PipelineOutput, PriorityStage, ResolvedCommand, TargetTrace, TierPreview, TraceReport,
    UserAlias,
};
pub use session::{
    ClarificationCandidate, InteractionSession, PendingClarification, PendingConfirmation,
    SessionManager, UiSurfaceId,
};
