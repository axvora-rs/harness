//! CLI for persistent goals.

use crate::error::{HarnessError, Result};
use crate::goal;
use crate::model::{UsageBasis, WaitKind};
use crate::store::Harness;

use super::print_json;

mod args;
mod exec;
mod export;
mod render;

pub use args::GoalCommand;

use GoalCommand::*;

fn acceptance(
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

pub(super) fn goal_command(h: &Harness, command: GoalCommand, json: bool) -> Result<()> {
    match command {
        Create {
            title,
            objective,
            requirements,
            accept,
            accept_requirements,
            accept_gates,
            repositories,
            paths,
            token_limit,
            call_limit,
            attempt_limit,
            duration_secs,
        } => {
            let goal = goal::create(
                h,
                goal::CreateRequest {
                    title: title.unwrap_or_else(|| objective.chars().take(60).collect()),
                    objective,
                    requirements,
                    acceptance: acceptance(accept, accept_requirements, accept_gates),
                    repositories,
                    paths,
                    token_limit,
                    model_call_limit: call_limit,
                    attempt_limit,
                    duration_limit_secs: duration_secs,
                },
            )?;
            if json {
                return print_json(&goal);
            }
            println!("created {} ({})", goal.id, goal.status.as_str());
            Ok(())
        }
        List { all } => {
            let goals = goal::list(h, all)?;
            if json {
                return print_json(&goals);
            }
            for goal in goals {
                println!(
                    "{} {} [{}] budget {}/{}",
                    goal.id,
                    goal.title,
                    goal.status.as_str(),
                    goal.usage.consumed_tokens,
                    goal.budget
                        .token_limit
                        .map(|limit| limit.to_string())
                        .unwrap_or_else(|| "unbounded".to_owned())
                );
            }
            Ok(())
        }
        Show { id } => {
            let goal = goal::show(h, &id)?;
            if json {
                return print_json(&goal);
            }
            render::show(&goal);
            Ok(())
        }
        Activate { id, actor, reason } => {
            let goal = goal::activate(h, &id, &actor, reason.as_deref())?;
            println!("{} is {}", goal.id, goal.status.as_str());
            Ok(())
        }
        Pause { id, actor, reason } => {
            let goal = goal::pause(h, &id, &actor, reason.as_deref())?;
            println!("{} is {}", goal.id, goal.status.as_str());
            Ok(())
        }
        Resume { id, actor, reason } => {
            let goal = goal::resume(h, &id, &actor, reason.as_deref())?;
            println!("{} is {}", goal.id, goal.status.as_str());
            Ok(())
        }
        Cancel { id, actor, reason } => {
            let goal = goal::cancel(h, &id, &actor, &reason)?;
            println!("{} is {}", goal.id, goal.status.as_str());
            Ok(())
        }
        Block {
            id,
            kind,
            reason,
            requirement,
        } => {
            let blocker = goal::block(h, &id, kind.into(), &reason, requirement.as_deref())?;
            println!("recorded {blocker}");
            Ok(())
        }
        Unblock { id, target } => {
            let cleared = goal::unblock(h, &id, target.as_deref().unwrap_or_default())?;
            println!("cleared {cleared} blocker(s)");
            Ok(())
        }
        Revise {
            id,
            actor,
            reason,
            title,
            objective,
            add_requirements,
            remove_requirements,
            add_accept,
            add_accept_requirements,
            add_accept_gates,
            remove_accept,
        } => {
            let goal = goal::revise(
                h,
                &id,
                goal::Revision {
                    actor,
                    reason,
                    title,
                    objective,
                    add_requirements,
                    remove_requirements,
                    add_acceptance: acceptance(
                        add_accept,
                        add_accept_requirements,
                        add_accept_gates,
                    ),
                    remove_acceptance: remove_accept,
                },
            )?;
            println!("{} revised to revision {}", goal.id, goal.revision);
            Ok(())
        }
        Budget {
            id,
            actor,
            tokens,
            calls,
            attempts,
            seconds,
        } => {
            let goal = goal::increase_budget(
                h,
                &id,
                &actor,
                tokens.unwrap_or(0),
                calls.unwrap_or(0),
                attempts.unwrap_or(0),
                seconds.unwrap_or(0),
            )?;
            println!(
                "{} budget revision {} ({} tokens, {} calls)",
                goal.id,
                goal.budget.revision,
                goal.budget
                    .token_limit
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "unbounded".to_owned()),
                goal.budget
                    .model_call_limit
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "unbounded".to_owned())
            );
            Ok(())
        }
        Lease {
            id,
            renew,
            release,
            epoch,
        } => {
            let fence = || {
                epoch.ok_or_else(|| {
                    HarnessError::Usage("--epoch is required for renewal or release".to_owned())
                })
            };
            if release {
                goal::release_lease(h, &id, fence()?)?;
                println!("released goal lease");
            } else if renew {
                let lease = goal::renew_lease(h, &id, fence()?)?;
                println!("renewed epoch {} until {}", lease.epoch, lease.expires_at);
            } else {
                let lease = goal::acquire_lease(h, &id)?;
                println!("acquired epoch {} until {}", lease.epoch, lease.expires_at);
            }
            Ok(())
        }
        Authorize { id, epoch } => {
            goal::authorize_execution(h, &id, epoch)?;
            println!("epoch {epoch} is current");
            Ok(())
        }
        Wait {
            id,
            kind,
            target,
            reason,
            deadline_secs,
        } => {
            let kind = WaitKind::parse(&kind)
                .ok_or_else(|| HarnessError::Usage(format!("unknown wait kind {kind}")))?;
            let wait = goal::add_wait(
                h,
                &id,
                kind,
                &target,
                reason.as_deref().unwrap_or("waiting"),
                deadline_secs,
            )?;
            println!("{wait}");
            Ok(())
        }
        Wake { id, target, event } => {
            let satisfied = goal::wake(h, &id, &target, &event)?;
            println!(
                "{}",
                if satisfied {
                    "wait satisfied"
                } else {
                    "wait already satisfied or unknown"
                }
            );
            Ok(())
        }
        Checkpoint { id, summary } => {
            let checkpoint = goal::checkpoint(h, &id, &summary)?;
            println!("{} recorded", checkpoint.id);
            Ok(())
        }
        Reserve { id, tokens, calls } => {
            let reservation = goal::reserve_budget(h, &id, tokens, calls)?;
            println!("{reservation}");
            Ok(())
        }
        Charge {
            id,
            reservation,
            basis,
            input,
            cached,
            output,
            calls,
            attempts,
            duration_ms,
            note,
        } => {
            let basis = UsageBasis::parse(&basis)
                .ok_or_else(|| HarnessError::Usage(format!("unknown usage basis {basis}")))?;
            let entry = goal::settle(
                h,
                &id,
                goal::Charge {
                    reservation,
                    basis,
                    input_tokens: input,
                    cached_input_tokens: cached,
                    output_tokens: output,
                    model_calls: calls,
                    attempts,
                    duration_ms,
                    note,
                },
            )?;
            println!(
                "{} charged {} tokens ({})",
                entry.id,
                entry.charged_tokens,
                entry.basis.as_str()
            );
            Ok(())
        }
        Decide { id } => {
            let report = goal::decide_round(h, &id)?;
            if json {
                return print_json(&serde_json::json!({
                    "goal": report.goal.id,
                    "status": report.goal.status.as_str(),
                    "continuation": report.continuation.describe(),
                    "progress": report.progress.map(|progress| format!("{progress:?}")),
                    "breaker": report.breaker.map(|breaker| breaker.as_str()),
                }));
            }
            println!("{}: {}", report.goal.id, report.continuation.describe());
            if let Some(lease) = &report.goal.lease {
                println!("  lease epoch {}", lease.epoch);
            }
            println!(
                "  progress: {:?}, breaker: {:?}",
                report.progress, report.breaker
            );
            Ok(())
        }
        Review { id } => {
            let review = goal::review(h, &id)?;
            if json {
                return print_json(&review);
            }
            render::review(&review);
            Ok(())
        }
        Prompt { id, out } => export::prompt(h, &id, out.as_deref(), json),
        Prompts { id } => export::prompts(h, &id, json),
        Begin { id, tokens, calls } => exec::begin(h, &id, tokens, calls, json),
        Finish { id, usage } => exec::finish(h, &id, usage, json),
        Recover { id } => exec::recover(h, &id, json),
        Executions { id } => exec::executions(h, &id, json),
        Run {
            id,
            tokens,
            calls,
            agent,
            timeout_secs,
        } => exec::run(h, &id, tokens, calls, agent, timeout_secs, json),
        Verify { id } => {
            let report = goal::verify(h, &id)?;
            if json {
                return print_json(&serde_json::json!({
                    "goal": report.goal,
                    "complete": report.complete,
                    "fingerprint": report.fingerprint,
                    "criteria": report.criteria.iter().map(|entry| serde_json::json!({
                        "id": entry.id,
                        "satisfied": entry.satisfied,
                        "detail": entry.detail,
                    })).collect::<Vec<_>>(),
                    "unverified_requirements": report.unverified_requirements,
                }));
            }
            println!("{}", report.describe());
            if report.complete {
                Ok(())
            } else {
                Err(HarnessError::Gate(format!(
                    "{} is not complete",
                    report.goal
                )))
            }
        }
        Complete { id, actor } => {
            let report = goal::complete(h, &id, &actor)?;
            if json {
                return print_json(&serde_json::json!({
                    "goal": report.goal,
                    "complete": report.complete,
                    "fingerprint": report.fingerprint,
                }));
            }
            println!("{} completed with verified evidence", report.goal);
            Ok(())
        }
    }
}
