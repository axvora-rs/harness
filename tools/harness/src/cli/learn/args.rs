//! Clap argument definitions for the `learn` command group.

use std::path::PathBuf;

use clap::{Subcommand, ValueEnum};

use crate::learning::model::ExperienceKind;

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum LearnKindArg {
    TaskCompleted,
    ErrorResolved,
    DeveloperCorrection,
    IntegrationPattern,
    ExplicitRequest,
}

impl From<LearnKindArg> for ExperienceKind {
    fn from(value: LearnKindArg) -> Self {
        match value {
            LearnKindArg::TaskCompleted => Self::TaskCompleted,
            LearnKindArg::ErrorResolved => Self::ErrorResolved,
            LearnKindArg::DeveloperCorrection => Self::DeveloperCorrection,
            LearnKindArg::IntegrationPattern => Self::IntegrationPattern,
            LearnKindArg::ExplicitRequest => Self::ExplicitRequest,
        }
    }
}

/// Learning subcommands.
// The record variant carries many optional evidence fields; boxing it would
// complicate clap parsing for no runtime benefit in a CLI process.
#[allow(clippy::large_enum_variant)]
#[derive(Subcommand, Debug)]
pub enum LearnCommand {
    /// Record a bounded engineering experience from a completed task.
    Record {
        #[arg(long)]
        task: Option<String>,
        #[arg(long, value_enum, default_value_t = LearnKindArg::ExplicitRequest)]
        kind: LearnKindArg,
        #[arg(long)]
        summary: String,
        #[arg(long)]
        requirement: Option<String>,
        #[arg(long = "capability")]
        capabilities: Vec<String>,
        #[arg(long = "decision")]
        decisions: Vec<String>,
        /// `capability::api` pair.
        #[arg(long = "api")]
        api: Vec<String>,
        #[arg(long = "pattern")]
        patterns: Vec<String>,
        /// `approach::error_class` pair.
        #[arg(long = "failed")]
        failed: Vec<String>,
        #[arg(long = "error")]
        errors: Vec<String>,
        #[arg(long = "fix")]
        fixes: Vec<String>,
        #[arg(long = "architecture")]
        architecture: Vec<String>,
        #[arg(long = "correction")]
        corrections: Vec<String>,
        /// `metric=value unit` performance observation.
        #[arg(long = "measure")]
        measurements: Vec<String>,
        #[arg(long = "evidence")]
        evidence: Vec<String>,
        #[arg(long)]
        axvora_version: Option<String>,
        /// Tokens consumed while producing this experience.
        #[arg(long, default_value_t = 0)]
        input_tokens: u64,
        #[arg(long, default_value_t = 0)]
        output_tokens: u64,
        /// Record at ecosystem scope (explicit promotion, not implicit).
        #[arg(long)]
        ecosystem: bool,
    },
    /// Print the structured reflection contract for an experience.
    Reflect {
        experience: String,
        #[arg(long)]
        max: Option<usize>,
    },
    /// Stage candidates deterministically or from an agent extraction reply.
    Extract {
        experience: String,
        /// JSON reply matching the reflection contract.
        #[arg(long)]
        from: Option<PathBuf>,
    },
    /// List staged, active, or historical knowledge.
    List {
        #[arg(long)]
        state: Option<String>,
        #[arg(long)]
        kind: Option<String>,
        /// List captured experiences instead of artifacts.
        #[arg(long)]
        experiences: bool,
        /// Filter experiences by session id.
        #[arg(long)]
        session: Option<String>,
    },
    /// Show one experience or artifact.
    Show {
        id: String,
        #[arg(long)]
        full: bool,
    },
    /// Validate a staged artifact against evidence.
    Validate { id: String },
    /// Explicitly approve validated knowledge.
    Approve {
        id: String,
        /// Asserted human or role label approving the knowledge (not authenticated).
        #[arg(long)]
        actor: String,
        #[arg(long)]
        rationale: String,
    },
    /// Reject staged or stale knowledge.
    Reject {
        id: String,
        #[arg(long)]
        reason: String,
    },
    /// Apply an approved skill patch to the skills tree.
    Apply { id: String },
    /// Retrieve bounded, relevant knowledge for a task or query.
    Recall {
        #[arg(long)]
        task: Option<String>,
        #[arg(long)]
        query: Option<String>,
        #[arg(long = "tag")]
        tags: Vec<String>,
        #[arg(long = "capability")]
        capabilities: Vec<String>,
        #[arg(long)]
        version: Option<String>,
        #[arg(long)]
        max: Option<usize>,
        /// Load full content for each hit (progressive disclosure level two).
        #[arg(long)]
        full: bool,
        /// Do not persist retrieval telemetry.
        #[arg(long)]
        no_record: bool,
    },
    /// Run the deterministic curator.
    Curator {
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        version: Option<String>,
    },
    /// Show learning cost and measured value.
    Metrics,
    /// Restore a prior artifact revision; it returns to VALIDATED.
    Rollback {
        id: String,
        #[arg(long)]
        revision: u64,
    },
    /// Record whether applying an artifact succeeded.
    Feedback {
        id: String,
        #[arg(long)]
        success: bool,
        #[arg(long)]
        failure: bool,
        /// Only tokens measured by the caller; never inferred.
        #[arg(long, default_value_t = 0)]
        tokens_saved: u64,
    },
    /// Analyze real baseline/treatment run reports.
    Evaluate {
        #[arg(long)]
        baseline: PathBuf,
        #[arg(long)]
        treatment: PathBuf,
    },
    /// Export, import, validate, or roll back portable knowledge packs.
    Pack {
        #[command(subcommand)]
        command: PackCommand,
    },
    /// Detect and patch knowledge made obsolete by AXVORA changes.
    Migrate {
        #[command(subcommand)]
        command: MigrateCommand,
    },
    /// Pin knowledge so the curator never transitions or prunes it.
    Pin {
        id: String,
        /// Remove the pin instead.
        #[arg(long)]
        off: bool,
    },
    /// Show the learning graph as JSON or Mermaid.
    Graph {
        #[arg(long, value_enum, default_value_t = GraphFormatArg::Json)]
        format: GraphFormatArg,
    },
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum GraphFormatArg {
    Json,
    Mermaid,
}

/// Knowledge migration operations.
#[derive(Subcommand, Debug)]
pub enum MigrateCommand {
    /// Detect affected knowledge and print the agent migration contract.
    Detect {
        #[arg(long)]
        version: Option<String>,
        /// Mark affected ACTIVE/APPROVED artifacts STALE.
        #[arg(long)]
        apply: bool,
    },
    /// Apply a structured migration reply from the agent.
    Apply { path: PathBuf },
}

/// Portable knowledge pack operations.
#[derive(Subcommand, Debug)]
pub enum PackCommand {
    /// Export trusted knowledge to a local pack file.
    Export {
        #[arg(long)]
        out: PathBuf,
        /// Export ecosystem-scoped knowledge instead of this project's.
        #[arg(long)]
        ecosystem: bool,
        /// Include APPROVED and VALIDATED knowledge, not only ACTIVE.
        #[arg(long)]
        all: bool,
        /// Export specific artifact ids (repeatable).
        #[arg(long = "artifact")]
        artifacts: Vec<String>,
    },
    /// Import a pack as staged knowledge; never activates it.
    Import {
        path: PathBuf,
        #[arg(long)]
        dry_run: bool,
        /// Stage version-incompatible artifacts as STALE instead of refusing.
        #[arg(long)]
        allow_incompatible: bool,
    },
    /// Validate a pack's checksum, content safety, scope, and compatibility.
    Validate {
        path: PathBuf,
        /// Fail if any artifact is incompatible with the current AXVORA version.
        #[arg(long)]
        strict: bool,
    },
    /// Roll back one import, rejecting artifacts unchanged since import.
    Rollback { pack_id: String },
}
