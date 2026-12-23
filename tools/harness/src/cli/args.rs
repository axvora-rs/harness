//! Clap argument types for every harness command.

use std::path::PathBuf;

use clap::{Parser, Subcommand};

use super::GoalCommand;
use super::context::ContextAction;
use super::learn::LearnCommand;
use super::values::{BlockerArg, FailureArg, TierArg};
use super::{CollabCommand, EcoCommand, RouteCommand};

/// AXVORA agentic engineering harness.
#[derive(Parser, Debug)]
#[command(name = "axvora-harness", version, about)]
pub struct Cli {
    /// Emit machine-readable JSON where supported.
    #[arg(long, global = true)]
    pub json: bool,
    /// Repository root (defaults to the current directory).
    #[arg(long, global = true)]
    pub root: Option<PathBuf>,
    /// Agent name recorded in the session.
    #[arg(long, global = true)]
    pub agent: Option<String>,
    #[command(subcommand)]
    pub command: Command,
}

/// Harness commands.
#[derive(Subcommand, Debug)]
pub enum Command {
    /// Create missing harness documents without overwriting existing ones.
    Init,
    /// Cross-session collaboration: mail, presence, intents, knowledge.
    Collab {
        #[command(subcommand)]
        command: CollabCommand,
    },
    /// Ecosystem-wide collaboration across repository checkouts.
    Ecosystem {
        #[command(subcommand)]
        command: EcoCommand,
    },
    /// Persistent goals: objectives, budgets, leases, evidence-driven completion.
    Goal {
        #[command(subcommand)]
        command: GoalCommand,
    },
    /// Show task, evidence, and blocker status.
    Status,
    /// Reconcile tasks with the requirements registry.
    Sync,
    /// Select and acquire the next ready task.
    Next {
        /// Specific task id instead of automatic selection.
        task: Option<String>,
    },
    /// Context Engine and token optimization operations.
    Context {
        #[command(subcommand)]
        action: Option<ContextAction>,
        /// Optional task id for backwards compatibility.
        task: Option<String>,
        /// Context profile name (minimal, balanced, deep, etc.).
        #[arg(long)]
        profile: Option<String>,
    },
    /// Run quality gates for one tier.
    Check {
        #[arg(long, value_enum, default_value_t = TierArg::Fast)]
        tier: TierArg,
        /// Record evidence against this task.
        #[arg(long)]
        task: Option<String>,
    },
    /// Run required gates and record evidence.
    Verify {
        task: Option<String>,
        /// Run only these gates (comma-free, repeatable).
        #[arg(long = "gate")]
        gates: Vec<String>,
        #[arg(long)]
        dry_run: bool,
    },
    /// Inspect or record a review.
    Review {
        task: Option<String>,
        #[arg(long)]
        pass: bool,
        #[arg(long)]
        fail: bool,
        #[arg(long)]
        reviewer: Option<String>,
        #[arg(long = "finding")]
        findings: Vec<String>,
    },
    /// Validate harness and repository state.
    Doctor,
    /// Run reproducible harness self-evaluations.
    Evaluate,
    /// Remove stale locks, temp files, and expired evidence.
    Gc {
        #[arg(long)]
        dry_run: bool,
    },
    /// Audit requirement verification coverage.
    Audit,
    /// Check release readiness.
    ReleaseCheck {
        /// Also execute release-tier gates.
        #[arg(long)]
        run_gates: bool,
    },
    /// Run workspace-scoped integration gates in the shared repository.
    WorkspaceCheck,
    /// Recover interrupted state and print the handoff.
    Resume,
    /// Write the session handoff.
    Handoff {
        #[arg(long = "note")]
        notes: Vec<String>,
        /// Also print the generated handoff.
        #[arg(long)]
        print: bool,
    },
    /// Task lifecycle operations.
    Task {
        #[command(subcommand)]
        command: TaskCommand,
    },
    /// Evidence inspection.
    Evidence {
        #[command(subcommand)]
        command: EvidenceCommand,
    },
    /// Engineering lesson registry.
    Lesson {
        #[command(subcommand)]
        command: LessonCommand,
    },
    /// External plugin operations (policy-gated stdio negotiation).
    Plugin {
        #[command(subcommand)]
        command: PluginCommand,
    },
    /// Version-aware AXVORA capability discovery.
    Capability {
        #[command(subcommand)]
        command: Option<CapabilityCommand>,
    },
    /// Business specification parsing, validation, planning, and application.
    Spec {
        #[command(subcommand)]
        command: SpecCommand,
    },
    /// Deployment topology validation.
    Topology {
        #[command(subcommand)]
        command: Option<TopologyCommand>,
    },
    /// Reusable application recipes.
    Recipe {
        #[command(subcommand)]
        command: Option<RecipeCommand>,
    },
    /// Continuous learning from verified AXVORA engineering work.
    Learn {
        #[command(subcommand)]
        command: LearnCommand,
    },
    /// Runtime-neutral agent discovery, routing, execution, and records.
    Agent {
        #[command(subcommand)]
        command: super::agent::AgentCommand,
    },
    /// Adaptive capability discovery and routing (recommendation only).
    Route {
        #[command(subcommand)]
        command: RouteCommand,
    },
}

/// Plugin subcommands.
#[derive(Subcommand, Debug)]
pub enum PluginCommand {
    /// Negotiate capabilities with an allowlisted stdio plugin.
    Negotiate {
        /// Plugin program to spawn (must be allowlisted via `--allow`).
        program: PathBuf,
        /// Argument passed to the plugin program (repeatable).
        #[arg(long = "arg")]
        args: Vec<String>,
        /// Allowlisted program path (repeatable, deny by default).
        #[arg(long = "allow")]
        allow: Vec<PathBuf>,
        /// Capability the manifest must advertise (repeatable, snake_case).
        #[arg(long = "require")]
        require: Vec<String>,
        /// Capability advertised by the presented manifest (repeatable).
        #[arg(long = "capability")]
        capability: Vec<String>,
        /// Response timeout in seconds.
        #[arg(long, default_value_t = 5)]
        timeout_secs: u64,
        /// Enable sandboxing with these writable directories (repeatable).
        #[arg(long = "sandbox-write")]
        sandbox_write: Vec<PathBuf>,
        /// Read-confined directories under sandbox (repeatable, Linux).
        #[arg(long = "sandbox-read")]
        sandbox_read: Vec<PathBuf>,
        /// Deny network access under sandbox (implies sandbox).
        #[arg(long = "no-network")]
        no_network: bool,
        /// Explicitly run without sandbox (not recommended for untrusted plugins).
        #[arg(long = "no-sandbox")]
        no_sandbox: bool,
    },
}

/// Task lifecycle subcommands.
#[derive(Subcommand, Debug)]
pub enum TaskCommand {
    /// Acquire a task lease.
    Start { task: Option<String> },
    /// Create or show the isolated Git worktree for an owned task.
    Worktree { task: String },
    /// Mark the active task implemented.
    Complete { task: Option<String> },
    /// Print one task.
    Show { task: String },
    /// Record a classified failure.
    Fail {
        task: Option<String>,
        #[arg(long, value_enum, default_value_t = FailureArg::Test)]
        kind: FailureArg,
        #[arg(long)]
        message: String,
    },
    /// Record a blocker.
    Block {
        task: Option<String>,
        #[arg(long, value_enum, default_value_t = BlockerArg::External)]
        kind: BlockerArg,
        #[arg(long)]
        reason: String,
    },
    /// Clear a blocker by blocker or task id.
    Unblock { target: String },
    /// Renew the active task lease (heartbeat); prints the fencing epoch.
    Heartbeat { task: Option<String> },
    /// Retry a failed task.
    Retry {
        task: Option<String>,
        /// Reset the attempt budget explicitly.
        #[arg(long)]
        reset: bool,
    },
}

/// Evidence subcommands.
#[derive(Subcommand, Debug)]
pub enum EvidenceCommand {
    /// List evidence for a task or the whole repository.
    List { task: Option<String> },
    /// Print one evidence record by id.
    Show { id: String },
}

/// Lesson subcommands.
#[derive(Subcommand, Debug)]
pub enum LessonCommand {
    /// Record one lesson.
    Add {
        #[arg(long)]
        summary: String,
        #[arg(long)]
        root_cause: String,
        #[arg(long)]
        guardrail: String,
        #[arg(long)]
        task: Option<String>,
        #[arg(long)]
        requirement: Option<String>,
    },
    /// List recorded lessons.
    List,
}

/// Capability discovery subcommands.
#[derive(Subcommand, Debug)]
pub enum CapabilityCommand {
    /// List capabilities, optionally filtered by version and tags.
    List {
        /// AXVORA version; defaults to every declared capability.
        #[arg(long)]
        version: Option<String>,
        /// Requirement tag filter (repeatable, any match).
        #[arg(long = "tag")]
        tags: Vec<String>,
    },
    /// Show one capability.
    Show { id: String },
    /// Resolve capabilities for a version and require tags to match.
    Resolve {
        #[arg(long)]
        version: String,
        /// Requirement tag filter (repeatable, any match).
        #[arg(long = "tag")]
        tags: Vec<String>,
        /// Tags that must resolve to at least one capability.
        #[arg(long = "require")]
        require: Vec<String>,
    },
    /// Verify catalog claims against Cargo metadata and source code.
    Verify {
        /// Target AXVORA version used for availability checks.
        #[arg(long)]
        version: Option<String>,
        /// Treat warnings as failures.
        #[arg(long)]
        strict: bool,
    },
}

/// Specification engine subcommands.
#[derive(Subcommand, Debug)]
pub enum SpecCommand {
    /// Parse and validate a specification without changing state.
    Check { path: PathBuf },
    /// Produce a dependency-ordered implementation plan.
    Plan {
        path: PathBuf,
        /// AXVORA version used to scope inferred capabilities.
        #[arg(long)]
        version: Option<String>,
    },
    /// Merge specification requirements into the registry.
    Apply {
        path: PathBuf,
        /// Print the merge result without writing requirements.toml.
        #[arg(long)]
        dry_run: bool,
        /// Replace conflicting requirements instead of failing.
        #[arg(long)]
        force: bool,
    },
    /// Emit minimal, agent-ready task context bundles.
    Tasks {
        path: PathBuf,
        /// AXVORA version used for capability and skill routing.
        #[arg(long)]
        version: Option<String>,
        /// Write one Markdown bundle per requirement into this directory.
        #[arg(long)]
        out: Option<PathBuf>,
    },
}

/// Deployment topology subcommands.
#[derive(Subcommand, Debug)]
pub enum TopologyCommand {
    /// Validate `.harness/topology.toml` (or an explicit path).
    Check { path: Option<PathBuf> },
    /// Print a summary of the configured topology.
    Show,
}

/// Recipe subcommands.
#[derive(Subcommand, Debug)]
pub enum RecipeCommand {
    /// List recipes, optionally filtered by AXVORA version.
    List {
        #[arg(long)]
        version: Option<String>,
    },
    /// Show one recipe.
    Show { id: String },
    /// Validate recipes against capabilities, gates, skills, and templates.
    Check {
        #[arg(long)]
        version: Option<String>,
        /// Treat warnings as failures.
        #[arg(long)]
        strict: bool,
    },
    /// Render a recipe template into a directory.
    Render {
        id: String,
        #[arg(long)]
        into: PathBuf,
        /// Template variable as key=value (repeatable).
        #[arg(long = "set")]
        variables: Vec<String>,
        #[arg(long)]
        force: bool,
        #[arg(long)]
        dry_run: bool,
    },
}
