//! Command-line interface.

use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};
use serde::Serialize;

use crate::error::{HarnessError, Result};
use crate::model::{BlockerKind, FailureKind, GateTier, TaskStatus};
use crate::store::Harness;

mod context;
mod plugin;
mod records;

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

/// Context Engine subcommands.
#[derive(Subcommand, Debug)]
pub enum ContextAction {
    /// Initialize context engine state and directories.
    Init,
    /// Build or re-index code and documentation.
    Index,
    /// Incrementally update indexes based on git-diff and file hashes.
    Update,
    /// Show context engine status, index freshness, and graph scale.
    Status,
    /// Search code symbols, docs, and knowledge graph using hybrid RRF.
    Query {
        query: String,
        #[arg(long, default_value_t = 10)]
        limit: usize,
    },
    /// Generate a token-budgeted repository map (LOD 0-4).
    Map {
        #[arg(default_value_t = 2)]
        lod: u8,
    },
    /// Perform change impact analysis on a module or symbol.
    Impact {
        target: String,
        #[arg(long, default_value_t = 2)]
        depth: usize,
    },
    /// Assemble a task-specific context package.
    Task {
        task: Option<String>,
        #[arg(long)]
        profile: Option<String>,
    },
    /// Safely compact session state and handoff into structured persistent memory.
    Compact,
    /// Show token usage and tool output optimization analytics.
    Usage,
    /// Run reproducible context optimization benchmarks.
    Benchmark,
    /// Validate context engine health and tool availability.
    Doctor,
    /// Run comprehensive context evaluation comparing pipelines.
    Evaluate,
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

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum TierArg {
    Fast,
    Standard,
    Security,
    Deep,
    Release,
}

impl From<TierArg> for GateTier {
    fn from(value: TierArg) -> Self {
        match value {
            TierArg::Fast => Self::Fast,
            TierArg::Standard => Self::Standard,
            TierArg::Security => Self::Security,
            TierArg::Deep => Self::Deep,
            TierArg::Release => Self::Release,
        }
    }
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum FailureArg {
    Compilation,
    Test,
    Architecture,
    Security,
    Dependency,
    Infrastructure,
    Permissions,
    Credentials,
    Flaky,
    Resource,
    Interrupted,
    Review,
}

impl From<FailureArg> for FailureKind {
    fn from(value: FailureArg) -> Self {
        match value {
            FailureArg::Compilation => Self::Compilation,
            FailureArg::Test => Self::Test,
            FailureArg::Architecture => Self::Architecture,
            FailureArg::Security => Self::Security,
            FailureArg::Dependency => Self::Dependency,
            FailureArg::Infrastructure => Self::Infrastructure,
            FailureArg::Permissions => Self::Permissions,
            FailureArg::Credentials => Self::Credentials,
            FailureArg::Flaky => Self::Flaky,
            FailureArg::Resource => Self::Resource,
            FailureArg::Interrupted => Self::Interrupted,
            FailureArg::Review => Self::Review,
        }
    }
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum BlockerArg {
    Infrastructure,
    Credentials,
    Permissions,
    External,
    Decision,
    Dependency,
    Resource,
    Flaky,
}

impl From<BlockerArg> for BlockerKind {
    fn from(value: BlockerArg) -> Self {
        match value {
            BlockerArg::Infrastructure => Self::Infrastructure,
            BlockerArg::Credentials => Self::Credentials,
            BlockerArg::Permissions => Self::Permissions,
            BlockerArg::External => Self::External,
            BlockerArg::Decision => Self::Decision,
            BlockerArg::Dependency => Self::Dependency,
            BlockerArg::Resource => Self::Resource,
            BlockerArg::Flaky => Self::Flaky,
        }
    }
}

fn print_json<T: Serialize>(value: &T) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

/// Parse arguments and execute one command.
pub fn run() -> Result<()> {
    let cli = Cli::parse();
    let Cli {
        json,
        root,
        agent,
        command,
    } = cli;
    let root = match root {
        Some(root) => root,
        None => std::env::current_dir()?,
    };

    // Plugin negotiation is stateless admission+negotiation; it must not
    // depend on (or mutate) project harness state.
    if let Command::Plugin {
        command:
            PluginCommand::Negotiate {
                program,
                args,
                allow,
                require,
                capability,
                timeout_secs,
                sandbox_write,
                sandbox_read,
                no_network,
                no_sandbox,
            },
    } = command
    {
        return plugin::negotiate(
            &root,
            plugin::NegotiateArgs {
                program,
                args,
                allow,
                require,
                capability,
                timeout_secs,
                sandbox_write,
                sandbox_read,
                no_network,
                no_sandbox,
            },
            json,
        );
    }

    if matches!(command, Command::Init) {
        let report = crate::store::init(&root)?;
        if json {
            print_json(&serde_json::json!({
                "created": report.created,
                "existing": report.existing,
            }))?;
        } else {
            println!("harness initialized at {}", root.join(".harness").display());
            for name in report.created {
                println!("  created {name}");
            }
            for name in report.existing {
                println!("  kept {name}");
            }
        }
        return Ok(());
    }

    let h = Harness::open(&root)?;
    if let Some(agent) = &agent {
        h.ensure_session(Some(agent))?;
    }
    let result = dispatch(&h, command, json);
    for warning in h.take_warnings() {
        eprintln!("warning: {warning}");
    }
    result
}

fn dispatch(h: &Harness, command: Command, json: bool) -> Result<()> {
    match command {
        Command::Init => Ok(()),
        Command::Plugin { .. } => Ok(()),
        Command::Status => {
            let report = crate::audit::status(h)?;
            if json {
                print_json(&serde_json::json!({
                    "session": report.session,
                    "active_task": report.active_task,
                    "next_ready": report.next_ready,
                    "tasks": report.task_counts,
                    "open_blockers": report.open_blockers,
                    "coverage_percent": report.coverage_percent,
                    "verified_requirements": report.verified,
                    "active_requirements": report.active,
                    "completed_this_session": report.completed_this_session,
                }))
            } else {
                println!("AXVORA harness status");
                println!(
                    "  session: {}",
                    report.session.as_deref().unwrap_or("(none)")
                );
                println!(
                    "  active task: {}",
                    report.active_task.as_deref().unwrap_or("(none)")
                );
                println!(
                    "  next ready: {}",
                    report.next_ready.as_deref().unwrap_or("(none)")
                );
                println!(
                    "  requirements: {}/{} verified ({}%)",
                    report.verified, report.active, report.coverage_percent
                );
                println!("  open blockers: {}", report.open_blockers);
                println!(
                    "  completed this session: {}",
                    report.completed_this_session
                );
                for (status, count) in report.task_counts {
                    println!("  tasks {status}: {count}");
                }
                Ok(())
            }
        }
        Command::Sync => {
            let report = crate::tasks::sync(h)?;
            println!("registry synchronized");
            println!("  added: {}", report.added.len());
            println!("  changed: {}", report.changed.len());
            println!("  invalidated: {}", report.invalidated.len());
            println!("  promoted: {}", report.promoted.len());
            println!("  parked: {}", report.blocked.len());
            Ok(())
        }
        Command::Next { task } => {
            let outcome = crate::tasks::start(h, task.as_deref())?;
            println!(
                "task {} is {} ({})",
                outcome.task,
                outcome.status.as_str(),
                if outcome.resumed {
                    "resumed"
                } else {
                    "acquired"
                }
            );
            Ok(())
        }
        Command::Context {
            action,
            task,
            profile,
        } => context::dispatch(h, action, task, profile, json),
        Command::Check { tier, task } => {
            let tier: GateTier = tier.into();
            let gates_file = h.gates()?;
            let selected: Vec<_> = gates_file.by_tier(tier).cloned().collect();
            if selected.is_empty() {
                return Err(HarnessError::Config(format!(
                    "no gates configured for tier {tier:?}"
                )));
            }
            let target = match task {
                Some(id) => {
                    let snapshot = h.snapshot()?;
                    let task = snapshot
                        .tasks
                        .by_id(&id)
                        .ok_or_else(|| HarnessError::Usage(format!("unknown task {id}")))?
                        .clone();
                    let requirements = h.requirements()?;
                    let requirement = requirements
                        .by_id(&task.requirement)
                        .ok_or_else(|| {
                            HarnessError::Config(format!(
                                "unknown requirement {}",
                                task.requirement
                            ))
                        })?
                        .clone();
                    let gates_file = h.gates()?;
                    let fingerprint = crate::evidence::fingerprint(h, &requirement, &gates_file)?;
                    Some((task, requirement, fingerprint))
                }
                None => None,
            };
            let mut all_passed = true;
            for gate in &selected {
                let outcome = crate::gates::run(h, gate)?;
                println!(
                    "{} {} ({} ms){}",
                    gate.id,
                    match outcome.status {
                        crate::model::EvidenceStatus::Pass => "PASS",
                        crate::model::EvidenceStatus::Fail => "FAIL",
                        crate::model::EvidenceStatus::Blocked => "BLOCKED",
                    },
                    outcome.duration_ms,
                    outcome
                        .note
                        .as_ref()
                        .map(|note| format!(": {note}"))
                        .unwrap_or_default()
                );
                if let Some((task, requirement, fingerprint)) = &target {
                    let record = crate::evidence::record_from_outcome(
                        h,
                        requirement,
                        task,
                        gate,
                        &outcome,
                        fingerprint,
                    )?;
                    crate::evidence::save(h, &record)?;
                }
                if outcome.status != crate::model::EvidenceStatus::Pass {
                    all_passed = false;
                }
            }
            if all_passed {
                Ok(())
            } else {
                Err(HarnessError::Gate(format!("{tier:?} tier failed")))
            }
        }
        Command::Verify {
            task,
            gates,
            dry_run,
        } => {
            let report = crate::tasks::verify(h, task.as_deref(), &gates, dry_run)?;
            for gate in &report.gates {
                println!(
                    "{} {:?} ({} ms){}",
                    gate.gate,
                    gate.status,
                    gate.duration_ms,
                    gate.evidence
                        .as_ref()
                        .map(|id| format!(" evidence {id}"))
                        .unwrap_or_default()
                );
            }
            println!(
                "{}: implementation={} verification={:?} (level {})",
                report.task,
                report.status.as_str(),
                report.verification_status.as_str(),
                report
                    .achieved_level
                    .map(|level| level.as_str())
                    .unwrap_or("none")
            );
            println!("{}", report.message);
            if report.dry_run || report.status == TaskStatus::Verified {
                Ok(())
            } else if report.status == TaskStatus::Failed {
                Err(HarnessError::Gate(report.message))
            } else {
                Ok(())
            }
        }
        Command::Review {
            task,
            pass,
            fail,
            reviewer,
            findings,
        } => {
            if pass && fail {
                return Err(HarnessError::Usage(
                    "--pass and --fail are mutually exclusive".to_owned(),
                ));
            }
            if pass || fail {
                let status = crate::review::apply(
                    h,
                    task.as_deref(),
                    pass,
                    reviewer.as_deref().unwrap_or("self"),
                    &findings,
                )?;
                println!("review recorded: task is {}", status.as_str());
                Ok(())
            } else {
                let report = crate::review::inspect(h, task.as_deref())?;
                for check in &report.checks {
                    println!("{} {}: {}", check.status.as_str(), check.name, check.detail);
                }
                if report.passed() {
                    Ok(())
                } else {
                    Err(HarnessError::Gate("review checks failed".to_owned()))
                }
            }
        }
        Command::Doctor => {
            let report = crate::doctor::run(h)?;
            if json {
                let diagnostics: Vec<_> = report
                    .diagnostics
                    .iter()
                    .map(|diagnostic| {
                        serde_json::json!({
                            "severity": diagnostic.severity.as_str(),
                            "area": diagnostic.area,
                            "message": diagnostic.message,
                        })
                    })
                    .collect();
                print_json(&serde_json::json!({
                    "ok": report.is_ok(),
                    "errors": report.errors(),
                    "warnings": report.warnings(),
                    "diagnostics": diagnostics,
                }))?;
            } else {
                for diagnostic in &report.diagnostics {
                    println!(
                        "{} [{}] {}",
                        diagnostic.severity.as_str(),
                        diagnostic.area,
                        diagnostic.message
                    );
                }
                println!(
                    "doctor: {} error(s), {} warning(s)",
                    report.errors(),
                    report.warnings()
                );
            }
            if report.is_ok() {
                Ok(())
            } else {
                Err(HarnessError::State(format!(
                    "doctor found {} error(s)",
                    report.errors()
                )))
            }
        }
        Command::Evaluate => {
            let report = crate::evaluate::run_all()?;
            for result in &report.results {
                println!(
                    "{} {} {}: {}",
                    if result.passed { "PASS" } else { "FAIL" },
                    result.id,
                    result.name,
                    result.detail
                );
            }
            let directory = h.evaluations_dir();
            std::fs::create_dir_all(&directory)?;
            let path = directory.join(format!("{}.json", crate::store::compact_now()));
            std::fs::write(&path, serde_json::to_vec_pretty(&report)?)?;
            println!(
                "{} passed, {} failed; report: {}",
                report.passed(),
                report.failed(),
                path.display()
            );
            if report.failed() == 0 {
                Ok(())
            } else {
                Err(HarnessError::Gate(format!(
                    "{} evaluation(s) failed",
                    report.failed()
                )))
            }
        }
        Command::Gc { dry_run } => records::gc(h, dry_run),
        Command::Audit => {
            let report = crate::audit::run(h)?;
            if json {
                let rows: Vec<_> = report
                    .requirements
                    .iter()
                    .map(|row| {
                        serde_json::json!({
                            "id": row.id,
                            "priority": row.priority.as_str(),
                            "lifecycle": format!("{:?}", row.lifecycle),
                            "task": row.task_status.map(|status| status.as_str()),
                            "required_level": row.required_level.as_str(),
                            "achieved_level": row.achieved_level.map(|level| level.as_str()),
                            "missing_gates": row.missing_gates,
                            "stale_records": row.stale_records,
                            "verified": row.verified(),
                        })
                    })
                    .collect();
                print_json(&serde_json::json!({
                    "active": report.active,
                    "verified": report.verified,
                    "coverage_percent": report.coverage_percent(),
                    "open_blockers": report.open_blockers.len(),
                    "requirements": rows,
                }))
            } else {
                println!(
                    "requirements: {}/{} verified ({}%)",
                    report.verified,
                    report.active,
                    report.coverage_percent()
                );
                for row in &report.requirements {
                    println!(
                        "  {} {:<10} {:<20} level {}/{} gates missing [{}]{}",
                        row.id,
                        row.priority.as_str(),
                        row.task_status.map(TaskStatus::as_str).unwrap_or("no-task"),
                        row.achieved_level
                            .map(|level| level.as_str())
                            .unwrap_or("none"),
                        row.required_level.as_str(),
                        row.missing_gates.join(", "),
                        if row.stale_records > 0 {
                            format!(" ({} stale records)", row.stale_records)
                        } else {
                            String::new()
                        }
                    );
                }
                if !report.open_blockers.is_empty() {
                    println!("open blockers:");
                    for blocker in &report.open_blockers {
                        println!(
                            "  {} {}: {}",
                            blocker.id,
                            blocker.task.as_deref().unwrap_or("-"),
                            blocker.reason
                        );
                    }
                }
                Ok(())
            }
        }
        Command::ReleaseCheck { run_gates } => {
            let report = crate::audit::release_check(h, run_gates)?;
            for issue in &report.issues {
                println!(
                    "{} {}",
                    if issue.blocking { "BLOCK" } else { "WARN " },
                    issue.message
                );
            }
            for (gate, status) in &report.gates_run {
                println!("release gate {gate}: {status:?}");
            }
            if report.ready() {
                println!("release check: {}", report.verification_status().as_str());
                Ok(())
            } else {
                Err(HarnessError::Gate("release check failed".to_owned()))
            }
        }
        Command::WorkspaceCheck => {
            let gates = h.gates()?;
            let workspace_gates: Vec<_> = gates
                .gates
                .iter()
                .filter(|gate| gate.scope == crate::model::VerificationScope::Workspace)
                .collect();
            if workspace_gates.is_empty() {
                return Err(HarnessError::Config(
                    "no workspace-scoped integration gates are configured".to_owned(),
                ));
            }
            let mut failed = false;
            for gate in workspace_gates {
                let outcome = crate::gates::run(h, gate)?;
                println!(
                    "{} {:?} ({} ms)",
                    gate.id, outcome.status, outcome.duration_ms
                );
                failed |= outcome.status != crate::model::EvidenceStatus::Pass;
            }
            if failed {
                Err(HarnessError::Gate(
                    "shared workspace integration gates did not all pass".to_owned(),
                ))
            } else {
                Ok(())
            }
        }
        Command::Resume => {
            let recovered = h.recover_expired_lease()?;
            let session = h.ensure_session(None)?;
            println!("session: {session}");
            if let Some(task) = recovered {
                println!("recovered interrupted task: {task}");
            }
            let handoff_path = h.harness_dir().join("handoff.md");
            let handoff = match std::fs::read_to_string(&handoff_path) {
                Ok(handoff) => handoff,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(error) => return Err(error.into()),
            };
            if handoff.trim().is_empty() {
                println!("no handoff recorded; run `just harness-next`");
            } else {
                println!("{handoff}");
            }
            Ok(())
        }
        Command::Handoff { notes, print } => {
            let path = h.write_handoff(&notes)?;
            println!("handoff written to {}", path.display());
            if print {
                println!("{}", std::fs::read_to_string(path)?);
            }
            Ok(())
        }
        Command::Task { command } => records::task_command(h, command, json),
        Command::Evidence { command } => records::evidence_command(h, command, json),
        Command::Lesson { command } => records::lesson_command(h, command, json),
    }
}
