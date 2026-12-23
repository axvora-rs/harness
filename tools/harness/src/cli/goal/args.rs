//! Clap arguments for the goal command group.

use clap::{Args, Subcommand};

use super::super::values::BlockerArg;

/// Usage fields shared by `goal finish`.
#[derive(Args, Debug)]
pub struct FinishArgs {
    /// Execution id returned by `goal begin`.
    #[arg(long)]
    pub execution: String,
    /// succeeded, failed, or interrupted.
    #[arg(long, default_value = "succeeded")]
    pub outcome: String,
    /// measured, estimated, or unknown.
    #[arg(long, default_value = "measured")]
    pub basis: String,
    #[arg(long, default_value_t = 0)]
    pub input: u64,
    #[arg(long, default_value_t = 0)]
    pub cached: u64,
    #[arg(long, default_value_t = 0)]
    pub output: u64,
    #[arg(long, default_value_t = 1)]
    pub calls: u64,
    #[arg(long, default_value_t = 1)]
    pub attempts: u64,
    #[arg(long, default_value_t = 0)]
    pub duration_ms: u64,
    #[arg(long)]
    pub note: Option<String>,
}

/// Persistent goal operations.
#[derive(Subcommand, Debug)]
pub enum GoalCommand {
    /// Create a draft goal.
    Create {
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        objective: String,
        /// Harness requirement in scope (repeatable).
        #[arg(long = "requirement")]
        requirements: Vec<String>,
        /// Manual acceptance criterion statement (repeatable).
        #[arg(long = "accept")]
        accept: Vec<String>,
        /// Acceptance criterion backed by a requirement (repeatable).
        #[arg(long = "accept-requirement")]
        accept_requirements: Vec<String>,
        /// Acceptance criterion backed by a gate (repeatable).
        #[arg(long = "accept-gate")]
        accept_gates: Vec<String>,
        /// AXVORA repository in scope (repeatable).
        #[arg(long = "repo")]
        repositories: Vec<String>,
        /// Implementation path in scope (repeatable).
        #[arg(long = "path")]
        paths: Vec<String>,
        #[arg(long)]
        token_limit: Option<u64>,
        #[arg(long)]
        call_limit: Option<u64>,
        #[arg(long)]
        attempt_limit: Option<u64>,
        #[arg(long)]
        duration_secs: Option<u64>,
    },
    /// List goals (terminal goals hidden unless --all).
    List {
        #[arg(long)]
        all: bool,
    },
    /// Show one goal, refreshing stale completion claims.
    Show { id: String },
    /// Authorize and activate a goal.
    Activate {
        id: String,
        #[arg(long)]
        actor: String,
        #[arg(long)]
        reason: Option<String>,
    },
    /// Pause a goal and release continuation authority.
    Pause {
        id: String,
        #[arg(long)]
        actor: String,
        #[arg(long)]
        reason: Option<String>,
    },
    /// Resume a paused, stalled, blocked, waiting, or budget-raised goal.
    Resume {
        id: String,
        #[arg(long)]
        actor: String,
        #[arg(long)]
        reason: Option<String>,
    },
    /// Cancel a goal permanently.
    Cancel {
        id: String,
        #[arg(long)]
        actor: String,
        #[arg(long)]
        reason: String,
    },
    /// Record a goal blocker.
    Block {
        id: String,
        #[arg(long, value_enum, default_value_t = BlockerArg::External)]
        kind: BlockerArg,
        #[arg(long)]
        reason: String,
        #[arg(long)]
        requirement: Option<String>,
    },
    /// Clear a blocker by id, requirement, or all.
    Unblock { id: String, target: Option<String> },
    /// Change the objective or acceptance criteria (invalidates completion).
    Revise {
        id: String,
        #[arg(long)]
        actor: String,
        #[arg(long)]
        reason: Option<String>,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        objective: Option<String>,
        #[arg(long = "add-requirement")]
        add_requirements: Vec<String>,
        #[arg(long = "remove-requirement")]
        remove_requirements: Vec<String>,
        #[arg(long = "add-accept")]
        add_accept: Vec<String>,
        #[arg(long = "add-accept-requirement")]
        add_accept_requirements: Vec<String>,
        #[arg(long = "add-accept-gate")]
        add_accept_gates: Vec<String>,
        #[arg(long = "remove-accept")]
        remove_accept: Vec<String>,
    },
    /// Explicitly raise goal limits (the only path out of budget_limited).
    Budget {
        id: String,
        #[arg(long)]
        actor: String,
        #[arg(long)]
        tokens: Option<u64>,
        #[arg(long)]
        calls: Option<u64>,
        #[arg(long)]
        attempts: Option<u64>,
        #[arg(long)]
        seconds: Option<u64>,
    },
    /// Acquire, renew, or release the continuation lease.
    Lease {
        id: String,
        #[arg(long)]
        renew: bool,
        #[arg(long)]
        release: bool,
        /// Required fencing epoch for renewal or release.
        #[arg(long)]
        epoch: Option<u64>,
    },
    /// Fence an execution attempt against the current lease epoch.
    Authorize {
        id: String,
        #[arg(long)]
        epoch: u64,
    },
    /// Add a durable wait condition (deduplicated by kind and target).
    Wait {
        id: String,
        #[arg(long, default_value = "dependency")]
        kind: String,
        target: String,
        #[arg(long)]
        reason: Option<String>,
        #[arg(long)]
        deadline_secs: Option<u64>,
    },
    /// Satisfy a wait condition by id or target; replay is a no-op.
    Wake {
        id: String,
        target: String,
        #[arg(long, default_value = "event")]
        event: String,
    },
    /// Record a checkpoint before handoff or compaction.
    Checkpoint { id: String, summary: String },
    /// Hold budget before a model call.
    Reserve {
        id: String,
        tokens: u64,
        #[arg(long, default_value_t = 1)]
        calls: u64,
    },
    /// Settle a reservation exactly once.
    Charge {
        id: String,
        #[arg(long)]
        reservation: String,
        #[arg(long, default_value = "measured")]
        basis: String,
        #[arg(long, default_value_t = 0)]
        input: u64,
        #[arg(long, default_value_t = 0)]
        cached: u64,
        #[arg(long, default_value_t = 0)]
        output: u64,
        #[arg(long, default_value_t = 1)]
        calls: u64,
        #[arg(long, default_value_t = 1)]
        attempts: u64,
        #[arg(long, default_value_t = 0)]
        duration_ms: u64,
        #[arg(long)]
        note: Option<String>,
    },
    /// Decide whether this session should continue the goal.
    Decide { id: String },
    /// Run the deterministic completion audit.
    Verify { id: String },
    /// Evidence-backed review of the goal's current session state.
    Review { id: String },
    /// Compose, validate, and export the next continuation prompt.
    Prompt {
        id: String,
        /// Write the prompt text here instead of stdout.
        #[arg(long)]
        out: Option<std::path::PathBuf>,
    },
    /// List persisted continuation-prompt provenance.
    Prompts { id: String },
    /// Prepare a durable execution: decide, compose, lease, reserve, start.
    Begin {
        id: String,
        #[arg(long)]
        tokens: u64,
        #[arg(long, default_value_t = 1)]
        calls: u64,
    },
    /// Settle an execution and apply its task outcome exactly once.
    Finish {
        id: String,
        #[command(flatten)]
        usage: FinishArgs,
    },
    /// Reconcile interrupted executions against task leases.
    Recover { id: String },
    /// List execution attempts for one goal.
    Executions { id: String },
    /// Execute the next ready task through the existing agent runtime.
    Run {
        id: String,
        #[arg(long)]
        tokens: u64,
        #[arg(long, default_value_t = 1)]
        calls: u64,
        #[arg(long)]
        agent: Option<String>,
        #[arg(long)]
        timeout_secs: Option<u64>,
    },
    /// Complete a goal only after a passing audit.
    Complete {
        id: String,
        #[arg(long)]
        actor: String,
    },
}
