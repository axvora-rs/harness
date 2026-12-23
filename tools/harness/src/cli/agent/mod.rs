//! `axvora-harness agent ...` subcommands.

use std::{collections::BTreeSet, path::PathBuf, time::Duration};

use clap::{Subcommand, ValueEnum};
use serde::Serialize;

use crate::{
    contracts::Capability,
    error::{HarnessError, Result},
    model::DataClassification,
    store::Harness,
};

use crate::agents::{
    descriptor::InventorySource,
    execution::{self, RunOptions},
    ids::{AgentId, RuntimeId},
    registry::AgentRegistry,
    routing::{RouteDecision, RouteRequest, resolve},
};

/// Agent runtime operations.
#[derive(Subcommand, Debug)]
pub enum AgentCommand {
    /// Probe installed runtimes, agent profiles, and models.
    Discover {
        #[arg(long)]
        runtime: Option<String>,
    },
    /// List configured and discovered agents.
    List {
        #[arg(long)]
        runtime: Option<String>,
    },
    /// Validate runtime and routing configuration.
    Doctor,
    /// Show one agent and its resolved model.
    Inspect { agent: String },
    /// Explain routing for a task without launching an agent.
    Resolve {
        #[arg(long)]
        task: Option<String>,
        #[arg(long)]
        kind: Option<String>,
        #[arg(long)]
        hint: Option<String>,
        #[arg(long)]
        data: Option<DataClassArg>,
        #[arg(long = "require")]
        require: Vec<String>,
        #[arg(long)]
        agent: Option<String>,
        #[arg(long)]
        context_tokens: Option<u64>,
        #[arg(long)]
        output_tokens: Option<u64>,
    },
    /// Run one agent, or explain the run with --dry-run.
    Run {
        #[arg(long)]
        task: Option<String>,
        #[arg(long)]
        agent: Option<String>,
        #[arg(long)]
        prompt: Option<String>,
        #[arg(long)]
        prompt_file: Option<PathBuf>,
        #[arg(long)]
        kind: Option<String>,
        #[arg(long)]
        hint: Option<String>,
        #[arg(long)]
        data: Option<DataClassArg>,
        #[arg(long = "require")]
        require: Vec<String>,
        #[arg(long)]
        context_tokens: Option<u64>,
        #[arg(long)]
        output_tokens: Option<u64>,
        #[arg(long)]
        timeout_secs: Option<u64>,
        #[arg(long)]
        profile: Option<String>,
        #[arg(long)]
        dry_run: bool,
    },
    /// Request cancellation of a running execution.
    Cancel { execution: String },
    /// Show one execution or all recorded executions.
    Status { execution: Option<String> },
    /// Resolve a workflow's stages in dependency order.
    Workflow { name: String },
}

/// Data classification accepted on the command line.
#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum DataClassArg {
    Public,
    Internal,
    Confidential,
    Restricted,
}

impl From<DataClassArg> for DataClassification {
    fn from(value: DataClassArg) -> Self {
        match value {
            DataClassArg::Public => Self::Public,
            DataClassArg::Internal => Self::Internal,
            DataClassArg::Confidential => Self::Confidential,
            DataClassArg::Restricted => Self::Restricted,
        }
    }
}

/// Execute one agent subcommand.
pub fn agent_command(h: &Harness, command: AgentCommand, json: bool) -> Result<()> {
    match command {
        AgentCommand::Discover { runtime } => discover(h, runtime.as_deref(), json),
        AgentCommand::List { runtime } => list(h, runtime.as_deref(), json),
        AgentCommand::Doctor => doctor(h, json),
        AgentCommand::Inspect { agent } => inspect(h, &agent, json),
        AgentCommand::Resolve {
            task,
            kind,
            hint,
            data,
            require,
            agent,
            context_tokens,
            output_tokens,
        } => resolve_command(
            h,
            ResolveArgs {
                task,
                kind,
                hint,
                data,
                require,
                agent,
                context_tokens,
                output_tokens,
            },
            json,
        ),
        AgentCommand::Run {
            task,
            agent,
            prompt,
            prompt_file,
            kind,
            hint,
            data,
            require,
            context_tokens,
            output_tokens,
            timeout_secs,
            profile,
            dry_run,
        } => {
            let prompt = match (prompt, prompt_file) {
                (Some(_), Some(_)) => {
                    return Err(HarnessError::Usage(
                        "--prompt and --prompt-file are mutually exclusive".to_owned(),
                    ));
                }
                (Some(prompt), None) => Some(prompt),
                (None, Some(path)) => Some(std::fs::read_to_string(path)?),
                (None, None) => None,
            };
            let report = execution::run(
                h,
                RunOptions {
                    agent,
                    task,
                    prompt,
                    task_kind: kind,
                    classification_hint: hint,
                    required: parse_capabilities(&require)?,
                    data_classification: data.map(DataClassification::from),
                    context_tokens,
                    output_tokens,
                    timeout: timeout_secs.map(Duration::from_secs),
                    context_profile: profile,
                    dry_run,
                    scope: None,
                },
            )?;
            if json {
                crate::cli::print_json(&report)?;
            } else {
                print_decision(&report.decision);
                if let Some(plan) = &report.plan {
                    println!("plan: {}", plan.arguments.join(" "));
                }
                if let Some(record) = &report.execution {
                    println!(
                        "execution {}: {} (exit {:?}, events {}, usage {:?})",
                        record.id,
                        record.status.as_str(),
                        record.exit_code,
                        record.event_count,
                        record.usage
                    );
                }
                if let Some(output) = &report.output {
                    println!("{output}");
                }
            }
            match report.execution.as_ref().map(|record| record.status) {
                Some(execution::ExecutionStatus::Failed | execution::ExecutionStatus::TimedOut) => {
                    Err(HarnessError::State(
                        "agent execution did not succeed".to_owned(),
                    ))
                }
                _ => Ok(()),
            }
        }
        AgentCommand::Cancel { execution } => {
            execution::request_cancel(h, &execution)?;
            if json {
                crate::cli::print_json(&serde_json::json!({
                    "execution": execution,
                    "cancellation_requested": true,
                }))?;
            } else {
                println!("cancellation requested for {execution}");
            }
            Ok(())
        }
        AgentCommand::Status { execution } => status(h, execution.as_deref(), json),
        AgentCommand::Workflow { name } => workflow(h, &name, json),
    }
}

fn parse_capabilities(values: &[String]) -> Result<Vec<Capability>> {
    values
        .iter()
        .map(|value| {
            Capability::parse(value)
                .ok_or_else(|| HarnessError::Usage(format!("unknown capability '{value}'")))
        })
        .collect()
}

fn registry(h: &Harness) -> AgentRegistry {
    AgentRegistry::load(h.root(), &h.config_file)
}

fn runtime_filter(raw: Option<&str>) -> Result<Option<RuntimeId>> {
    raw.map(|raw| {
        RuntimeId::new(raw.to_owned())
            .map_err(|error| HarnessError::Usage(format!("invalid runtime id: {error}")))
    })
    .transpose()
}

mod execute;
mod inventory;

use execute::{ResolveArgs, resolve_command, status, workflow};
use inventory::{discover, doctor, inspect, list};

fn print_decision(decision: &RouteDecision) {
    match &decision.rule {
        Some(rule) => println!("rule: {rule} ({:?})", decision.rule_source),
        None => println!("rule: none"),
    }
    println!(
        "selected: {}",
        decision
            .selected
            .as_ref()
            .map(ToString::to_string)
            .unwrap_or_else(|| "none".to_owned())
    );
    for candidate in &decision.candidates {
        println!(
            "  {} score={} {}",
            candidate.agent,
            candidate.score,
            if candidate.accepted {
                "accepted"
            } else {
                "rejected"
            }
        );
        for reason in &candidate.reasons {
            println!("    {:?}: {}", reason.code, reason.detail);
        }
    }
    for note in &decision.notes {
        println!("  note {:?}: {}", note.code, note.detail);
    }
}
