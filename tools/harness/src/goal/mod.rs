//! Persistent, collaborative, budget-aware goal execution.
//!
//! The goal engine composes existing harness state instead of duplicating it:
//! requirements and tasks define the work, evidence defines completion,
//! sessions and leases define authority, the snapshot journal defines
//! persistence, and the collaboration fabric carries peer coordination.
//! Continuation is event-driven: a decision either names one ready task or the
//! exact durable condition to wait for, and never spends model tokens polling.

mod budget;
mod capability;
mod commands;
mod completion;
mod compose;
mod context_brief;
mod continuation;
mod coordination;
mod decide;
mod execute;
mod ledger;
mod lifecycle;
mod progress;
mod prompt;
mod recovery;
mod render_prompt;
mod review;
mod runtime;

pub use commands::{
    AcceptanceSpec, CreateRequest, Revision, activate, cancel, create, list, pause, refresh,
    resume, revise, show,
};
pub use completion::{CompletionReport, CriterionReport, claim_is_fresh, evaluate};
pub use compose::{ContinuationPrompt, SelectedSkill, compose, compose_validated};
pub use continuation::{Continuation, Request, StopReason, WaitReason, decide, ready_task};
pub use coordination::{
    acquire_lease, add_wait, authorize_execution, block, checkpoint, release_lease, renew_lease,
    unblock, wake,
};
pub use decide::{DecisionReport, complete, decide as decide_round, verify};
pub use execute::{
    ExecutionTicket, FinishReport, FinishRequest, MAX_EXECUTIONS, Outcome, begin, finish,
};
pub use ledger::{Charge, increase as increase_budget, reserve as reserve_budget, settle};
pub use lifecycle::{activate as activate_lifecycle, transition};
pub use progress::{BreakerReason, ProgressClass, RoundOutcome, breaker, fingerprint};
pub use prompt::{
    PromptFinding, PromptMeta, PromptValidation, Severity, validate as validate_prompt,
};
pub use recovery::recover;
pub use review::{SessionReview, review};
pub use runtime::{RunOutcome, RunRequest, require_runtime, run as run_runtime, usage_basis};
