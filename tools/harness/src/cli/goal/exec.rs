//! Execution-ledger commands: begin, finish, recover, and list.

use crate::error::{HarnessError, Result};
use crate::goal;
use crate::model::UsageBasis;
use crate::store::Harness;

use super::args::FinishArgs;
use super::print_json;

pub(super) fn begin(h: &Harness, id: &str, tokens: u64, calls: u64, json: bool) -> Result<()> {
    let ticket = goal::begin(h, id, tokens, calls)?;
    if json {
        return print_json(&ticket);
    }
    println!(
        "execution {} prepared: task {}, reservation {}, goal epoch {}",
        ticket.id, ticket.task, ticket.reservation, ticket.lease_epoch
    );
    println!(
        "prompt {} ({} chars)",
        ticket.prompt.id,
        ticket.prompt.text.chars().count()
    );
    Ok(())
}

pub(super) fn finish(h: &Harness, id: &str, usage: FinishArgs, json: bool) -> Result<()> {
    let outcome = match usage.outcome.as_str() {
        "succeeded" => goal::Outcome::Succeeded,
        "failed" => goal::Outcome::Failed,
        "interrupted" => goal::Outcome::Interrupted,
        other => {
            return Err(HarnessError::Usage(format!(
                "unknown execution outcome {other}"
            )));
        }
    };
    let basis = UsageBasis::parse(&usage.basis)
        .ok_or_else(|| HarnessError::Usage(format!("unknown usage basis {}", usage.basis)))?;
    let report = goal::finish(
        h,
        id,
        goal::FinishRequest {
            execution: usage.execution,
            outcome,
            basis,
            input_tokens: usage.input,
            cached_input_tokens: usage.cached,
            output_tokens: usage.output,
            model_calls: usage.calls,
            attempts: usage.attempts,
            duration_ms: usage.duration_ms,
            note: usage.note,
        },
    )?;
    if json {
        return print_json(&report);
    }
    println!(
        "execution {} {}; task {} is {}; usage {}",
        report.execution.id,
        if report.settled {
            "settled"
        } else {
            "already settled"
        },
        report.task,
        report.task_status,
        report.usage_entry.as_deref().unwrap_or("-")
    );
    Ok(())
}

pub(super) fn recover(h: &Harness, id: &str, json: bool) -> Result<()> {
    let recovered = goal::recover(h, id)?;
    if json {
        return print_json(&recovered);
    }
    if recovered.is_empty() {
        println!("no interrupted executions");
    }
    for execution in recovered {
        println!("recovered {execution}");
    }
    Ok(())
}

pub(super) fn executions(h: &Harness, id: &str, json: bool) -> Result<()> {
    let goal = goal::show(h, id)?;
    if json {
        return print_json(&goal.executions);
    }
    if goal.executions.is_empty() {
        println!("no executions recorded");
    }
    for execution in &goal.executions {
        println!(
            "{} {} task={} session={} prompt={} usage={}",
            execution.id,
            execution.status.as_str(),
            execution.task,
            execution.session,
            execution.prompt,
            execution.usage_entry.as_deref().unwrap_or("-")
        );
    }
    Ok(())
}

pub(super) fn run(
    h: &Harness,
    id: &str,
    tokens: u64,
    calls: u64,
    agent: Option<String>,
    timeout_secs: Option<u64>,
    json: bool,
) -> Result<()> {
    goal::require_runtime(h, agent.as_deref())?;
    let outcome = goal::run_runtime(
        h,
        id,
        goal::RunRequest {
            agent,
            tokens,
            calls,
            timeout_secs,
        },
    )?;
    if json {
        return print_json(&outcome);
    }
    println!(
        "execution {} runtime {} success={} task {} is {}",
        outcome.execution,
        outcome.runtime_execution.as_deref().unwrap_or("-"),
        outcome.success,
        outcome.task,
        outcome.task_status
    );
    println!(
        "  usage {} ({}), output {} chars",
        outcome.usage_entry.as_deref().unwrap_or("-"),
        match outcome.basis {
            crate::model::UsageBasis::Measured => "measured",
            crate::model::UsageBasis::Estimated => "estimated",
            crate::model::UsageBasis::Unknown => "unknown",
        },
        outcome.output_chars
    );
    Ok(())
}

pub(super) fn acceptance(
    statements: Vec<String>,
    requirements: Vec<String>,
    gates: Vec<String>,
) -> Vec<goal::AcceptanceSpec> {
    let mut specs: Vec<goal::AcceptanceSpec> = statements
        .into_iter()
        .map(|statement| goal::AcceptanceSpec {
            statement,
            requirement: None,
            gate: None,
        })
        .collect();
    specs.extend(
        requirements
            .into_iter()
            .map(|requirement| goal::AcceptanceSpec {
                statement: format!("{requirement} is verified with fresh evidence"),
                requirement: Some(requirement),
                gate: None,
            }),
    );
    specs.extend(gates.into_iter().map(|gate| goal::AcceptanceSpec {
        statement: format!("gate {gate} passes with fresh evidence"),
        gate: Some(gate),
        requirement: None,
    }));
    specs
}
