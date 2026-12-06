//! Command-line interface.

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use clap::{Parser, Subcommand, ValueEnum};
use serde::Serialize;

use crate::error::{HarnessError, Result};
use crate::model::{BlockerKind, FailureKind, GateTier, Lesson, TaskStatus};
use crate::store::Harness;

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
        } => {
            match action {
                Some(ContextAction::Init) => {
                    let msg = crate::context::init(h.root())?;
                    if json {
                        print_json(&serde_json::json!({ "status": "ok", "message": msg }))?;
                    } else {
                        println!("{msg}");
                    }
                }
                Some(ContextAction::Index) => {
                    let summary = crate::context::index_all(h.root())?;
                    if json {
                        print_json(&summary)?;
                    } else {
                        println!("Context indexing completed:");
                        println!("  Crates indexed: {}", summary.crates_indexed);
                        println!("  Symbols indexed: {}", summary.symbols_indexed);
                        println!("  Documents indexed: {}", summary.documents_indexed);
                        println!("  Doc sections: {}", summary.sections_indexed);
                        println!(
                            "  Fingerprinted files: {}",
                            summary.total_files_fingerprinted
                        );
                    }
                }
                Some(ContextAction::Update) => {
                    let summary = crate::context::update_incremental(h.root())?;
                    if json {
                        print_json(&summary)?;
                    } else {
                        println!("Context incremental update completed:");
                        println!("  Dirty files: {}", summary.dirty_files_count);
                        println!("  Modified files: {}", summary.modified_files_count);
                        println!("  Deleted files: {}", summary.deleted_files_count);
                        println!("  Reindexed: {}", summary.reindexed);
                        println!("  Total symbols: {}", summary.total_symbols);
                    }
                }
                Some(ContextAction::Status) => {
                    let status = crate::context::status(h.root())?;
                    if json {
                        print_json(&status)?;
                    } else {
                        println!("AXVORA Context Engine Status (v{})", status.version);
                        println!(
                            "  Freshness: {}",
                            if status.is_fresh { "FRESH" } else { "STALE" }
                        );
                        println!("  Indexed files: {}", status.indexed_files);
                        println!("  Modified files: {}", status.modified_files);
                        println!(
                            "  Crates: {} ({} symbols)",
                            status.crates_count, status.symbols_count
                        );
                        println!("  Doc sections: {}", status.doc_sections);
                        println!(
                            "  Graph: {} nodes, {} edges",
                            status.graph_nodes, status.graph_edges
                        );
                        println!(
                            "  RTK proxy: {} ({})",
                            if status.rtk_enabled {
                                "enabled"
                            } else {
                                "disabled"
                            },
                            if status.rtk_active {
                                "active"
                            } else {
                                "fallback"
                            }
                        );
                    }
                }
                Some(ContextAction::Query { query, limit }) => {
                    let cfg = crate::context::load_config(h.root())?;
                    let semantic = crate::context::SemanticIndex::load(h.root())?;
                    let doc_idx = crate::context::DocIndex::load(h.root())?;
                    let graph =
                        crate::context::KnowledgeGraph::load(h.root(), &cfg.graph.graph_path).ok();
                    let dirty = crate::context::detect_dirty_files(h.root());
                    let dirty_vec: Vec<String> = dirty.into_iter().collect();

                    let retriever = crate::context::HybridRetriever::new(
                        semantic.as_ref(),
                        doc_idx.as_ref(),
                        graph.as_ref(),
                        Some(&dirty_vec),
                    );
                    let results = retriever.query(&query, limit);

                    if json {
                        print_json(&results)?;
                    } else {
                        println!(
                            "Hybrid Query Results for '{query}' ({} matches):\n",
                            results.len()
                        );
                        for r in results {
                            let line_str = r
                                .line_range
                                .map(|(s, e)| format!(":{s}-{e}"))
                                .unwrap_or_default();
                            println!(
                                "- [{:.4}] {} ({}) — {}{}",
                                r.rrf_score, r.title, r.category, r.source, line_str
                            );
                            if !r.snippet.is_empty() {
                                println!("    {}", r.snippet.lines().next().unwrap_or(""));
                            }
                        }
                    }
                }
                Some(ContextAction::Map { lod }) => {
                    let cfg = crate::context::load_config(h.root())?;
                    let semantic =
                        crate::context::SemanticIndex::load(h.root())?.ok_or_else(|| {
                            HarnessError::State(
                                "semantic index missing; run `just context-index` first"
                                    .to_string(),
                            )
                        })?;
                    let graph =
                        crate::context::KnowledgeGraph::load(h.root(), &cfg.graph.graph_path).ok();

                    let map = crate::context::generate_map(
                        h.root(),
                        &semantic,
                        graph.as_ref(),
                        lod,
                        &cfg.repomap.budgets,
                    )?;
                    if json {
                        print_json(&map)?;
                    } else {
                        println!("{}", map.content);
                        eprintln!(
                            "\n[RepoMap LOD {lod}: ~{} tokens, budget: {}]",
                            map.token_estimate, map.max_budget
                        );
                    }
                }
                Some(ContextAction::Impact { target, depth }) => {
                    let cfg = crate::context::load_config(h.root())?;
                    let graph =
                        crate::context::KnowledgeGraph::load(h.root(), &cfg.graph.graph_path)?;
                    let impact = graph.impact_analysis(&target, depth);

                    if json {
                        print_json(&impact)?;
                    } else {
                        println!("Change Impact Analysis for '{target}':");
                        println!("  Matching roots: {:?}", impact.matching_roots);
                        println!("  Total affected nodes: {}", impact.affected_nodes_count);
                        println!("  Dependent crates: {:?}", impact.dependent_crates);
                        println!("  Direct relations (up to 25):");
                        for rel in &impact.direct_relations {
                            println!(
                                "    - {} --{}--> {}",
                                rel.caller_label, rel.relation, rel.target_id
                            );
                        }
                    }
                }
                Some(ContextAction::Task { task, profile }) => {
                    let target_task = task.as_deref();
                    let prof = profile.as_deref();
                    let pkg = crate::context::assemble_task_context(h, target_task, prof)?;
                    if json {
                        print_json(&pkg)?;
                    } else {
                        println!("{}", pkg.content);
                        eprintln!(
                            "\n[Task Context Package: ~{} tokens (budget: {})]",
                            pkg.estimated_tokens, pkg.max_budget
                        );
                    }
                }
                Some(ContextAction::Compact) => {
                    let compacted = crate::context::compact_session(h)?;
                    if json {
                        print_json(&serde_json::json!({ "status": "ok", "compacted": compacted }))?;
                    } else {
                        println!("{compacted}");
                        println!("Session compacted and persisted to .harness/context/memory/.");
                    }
                }
                Some(ContextAction::Usage) => {
                    let analytics = crate::context::UsageAnalytics::load(h.root())?;
                    if json {
                        print_json(&analytics)?;
                    } else {
                        println!("{}", analytics.render_report());
                    }
                }
                Some(ContextAction::Benchmark) => {
                    let report = crate::context::run_benchmarks(h.root())?;
                    if json {
                        print_json(&report)?;
                    } else {
                        println!("AXVORA Context Engineering Benchmarks");
                        println!("Generated at: {}", report.generated_at);
                        println!(
                            "Average token reduction: {:.1}%",
                            report.average_token_reduction_pct
                        );
                        println!(
                            "Average tool output byte reduction: {:.1}%",
                            report.average_tool_reduction_pct
                        );
                        println!(
                            "Optimization target met (>=40% tokens, >=50% tool bytes): {}",
                            report.target_met
                        );
                        println!("\nScenarios:");
                        for s in &report.scenarios {
                            println!(
                                "- {}: baseline {} tokens -> optimized {} tokens (-{:.1}%), tool bytes (-{:.1}%)",
                                s.name,
                                s.baseline_tokens,
                                s.full_pipeline_tokens,
                                s.token_reduction_pct,
                                s.tool_bytes_reduction_pct
                            );
                        }
                    }
                }
                Some(ContextAction::Doctor) => {
                    let report = crate::context::run_doctor(h.root())?;
                    if json {
                        print_json(&report)?;
                    } else {
                        println!("AXVORA Context Engine Doctor Report");
                        println!(
                            "Overall Health: {}",
                            if report.healthy {
                                "HEALTHY"
                            } else {
                                "ATTENTION NEEDED"
                            }
                        );
                        for item in &report.items {
                            println!("- [{}] {}: {}", item.status, item.name, item.message);
                            if let Some(detail) = &item.detail {
                                println!("    {}", detail);
                            }
                        }
                    }
                }
                Some(ContextAction::Evaluate) => {
                    let report = crate::context::run_benchmarks(h.root())?;
                    if json {
                        print_json(&report)?;
                    } else {
                        println!(
                            "AXVORA Context Evaluation Completed (report saved to .harness/context/evaluations/benchmark_report.json)"
                        );
                        println!(
                            "Token reduction: {:.1}%, Tool output compression: {:.1}%",
                            report.average_token_reduction_pct, report.average_tool_reduction_pct
                        );
                    }
                }
                None => {
                    let target_task = task.as_deref();
                    let prof = profile.as_deref();
                    let pkg = crate::context::assemble_task_context(h, target_task, prof)?;
                    if json {
                        print_json(&pkg)?;
                    } else {
                        println!("{}", pkg.content);
                    }
                }
            }
            Ok(())
        }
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
        Command::Gc { dry_run } => gc(h, dry_run),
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
            let handoff =
                std::fs::read_to_string(h.harness_dir().join("handoff.md")).unwrap_or_default();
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
        Command::Task { command } => task_command(h, command, json),
        Command::Evidence { command } => evidence_command(h, command, json),
        Command::Lesson { command } => lesson_command(h, command, json),
    }
}

fn task_command(h: &Harness, command: TaskCommand, json: bool) -> Result<()> {
    match command {
        TaskCommand::Start { task } => {
            let outcome = crate::tasks::start(h, task.as_deref())?;
            println!("{} {}", outcome.task, outcome.status.as_str());
            Ok(())
        }
        TaskCommand::Worktree { task } => {
            let path = crate::worktree::create(h, &task)?;
            println!("{task} worktree: {}", path.display());
            Ok(())
        }
        TaskCommand::Complete { task } => {
            let id = crate::tasks::complete(h, task.as_deref())?;
            println!("{id} IMPLEMENTED");
            Ok(())
        }
        TaskCommand::Show { task } => {
            let task = crate::tasks::show(h, &task)?;
            if json {
                print_json(&task)
            } else {
                println!(
                    "{} {} [implementation={} verification={}]",
                    task.id,
                    task.title,
                    task.status.as_str(),
                    task.verification_status.as_str()
                );
                println!("  requirement: {}", task.requirement);
                println!("  priority: {}", task.priority.as_str());
                println!("  attempts: {}/{}", task.attempts, task.max_attempts);
                if let Some(failure) = &task.last_failure {
                    println!("  last failure: {:?}: {}", failure.kind, failure.message);
                }
                for note in &task.notes {
                    println!("  note: {note}");
                }
                Ok(())
            }
        }
        TaskCommand::Fail {
            task,
            kind,
            message,
        } => {
            let id = crate::tasks::fail(h, task.as_deref(), kind.into(), &message)?;
            println!("{id} FAILED");
            Ok(())
        }
        TaskCommand::Block { task, kind, reason } => {
            let blocker = crate::tasks::block(h, task.as_deref(), kind.into(), &reason)?;
            println!("blocker {blocker} recorded");
            Ok(())
        }
        TaskCommand::Unblock { target } => {
            let cleared = crate::tasks::unblock(h, &target)?;
            println!("cleared: {}", cleared.join(", "));
            Ok(())
        }
        TaskCommand::Retry { task, reset } => {
            let id = crate::tasks::retry(h, task.as_deref(), reset)?;
            println!("{id} returned to the ready queue");
            Ok(())
        }
    }
}

fn evidence_command(h: &Harness, command: EvidenceCommand, json: bool) -> Result<()> {
    let records = crate::evidence::load_all(h)?;
    match command {
        EvidenceCommand::List { task } => {
            let selected: Vec<_> = records
                .iter()
                .filter(|record| task.as_ref().is_none_or(|task| &record.task == task))
                .collect();
            if json {
                print_json(&selected)
            } else if selected.is_empty() {
                println!("no evidence recorded");
                Ok(())
            } else {
                for record in selected {
                    println!("{} {}", record.id, crate::evidence::describe(record));
                }
                Ok(())
            }
        }
        EvidenceCommand::Show { id } => {
            let record = records
                .iter()
                .find(|record| record.id == id)
                .ok_or_else(|| HarnessError::Usage(format!("unknown evidence {id}")))?;
            if json {
                print_json(record)
            } else {
                println!("{}", crate::evidence::describe(record));
                println!("  command: {}", record.command.join(" "));
                println!("  exit code: {:?}", record.exit_code);
                println!("  fingerprint: {}", record.fingerprint.digest);
                if !record.output_tail.is_empty() {
                    println!("  output tail:\n{}", record.output_tail);
                }
                Ok(())
            }
        }
    }
}

fn lesson_command(h: &Harness, command: LessonCommand, json: bool) -> Result<()> {
    match command {
        LessonCommand::Add {
            summary,
            root_cause,
            guardrail,
            task,
            requirement,
        } => {
            let lesson = h.update_lessons(|lessons| {
                let lesson = Lesson {
                    id: format!(
                        "L-{}-{}",
                        crate::store::compact_now(),
                        lessons.lessons.len() + 1
                    ),
                    created_at: crate::store::now_rfc3339(),
                    task,
                    requirement,
                    summary,
                    root_cause,
                    guardrail,
                    status: "recorded".to_owned(),
                };
                lessons.lessons.push(lesson.clone());
                Ok(lesson)
            })?;
            println!("lesson {} recorded", lesson.id);
            Ok(())
        }
        LessonCommand::List => {
            let lessons = h.lessons()?;
            if json {
                print_json(&lessons)
            } else if lessons.lessons.is_empty() {
                println!("no lessons recorded");
                Ok(())
            } else {
                for lesson in lessons.lessons {
                    println!("{} {}: {}", lesson.id, lesson.created_at, lesson.summary);
                    if !lesson.guardrail.is_empty() {
                        println!("  guardrail: {}", lesson.guardrail);
                    }
                }
                Ok(())
            }
        }
    }
}

fn gc(h: &Harness, dry_run: bool) -> Result<()> {
    let mut removed = 0usize;
    let lock = h.harness_dir().join(".lock");
    if lock.exists() {
        let stale = std::fs::metadata(&lock)
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age.as_secs() > h.config.execution.stale_lock_secs);
        if stale {
            if dry_run {
                println!("would remove stale lock");
            } else {
                std::fs::remove_file(&lock)?;
                println!("removed stale lock");
            }
            removed += 1;
        }
    }

    for entry in std::fs::read_dir(h.harness_dir())? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') && name.contains(".tmp.") {
            if dry_run {
                println!("would remove temporary file {name}");
            } else {
                std::fs::remove_file(entry.path())?;
                println!("removed temporary file {name}");
            }
            removed += 1;
        }
    }

    let retention = Duration::from_secs(h.config.evidence.retention_days.saturating_mul(86_400));
    let cutoff = SystemTime::now().checked_sub(retention);
    let snapshot = h.snapshot()?;
    let verified: std::collections::BTreeSet<String> = snapshot
        .tasks
        .tasks
        .iter()
        .filter(|task| task.status == TaskStatus::Verified)
        .map(|task| task.id.clone())
        .collect();
    let records = crate::evidence::load_all(h)?;
    for record in records {
        if !verified.contains(&record.task) {
            continue;
        }
        let path = h
            .evidence_dir()
            .join(&record.task)
            .join(format!("{}.json", record.id));
        let modified = std::fs::metadata(&path)
            .and_then(|metadata| metadata.modified())
            .ok();
        let expired = match (modified, cutoff) {
            (Some(modified), Some(cutoff)) => modified < cutoff,
            _ => false,
        };
        if expired {
            if dry_run {
                println!("would remove expired evidence {}", record.id);
            } else {
                std::fs::remove_file(&path)?;
                println!("removed expired evidence {}", record.id);
            }
            removed += 1;
        }
    }

    println!(
        "{} {} item(s)",
        if dry_run { "would remove" } else { "removed" },
        removed
    );
    Ok(())
}
