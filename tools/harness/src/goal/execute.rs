//! Durable goal execution attempts: prepare, reserve, start, settle, and
//! recover.
//!
//! The attempt ledger is written before the task starts. A crash between the
//! budget hold and the task start is recoverable: a prepared attempt releases
//! its hold because no model ran, while a running attempt settles its hold as
//! unknown usage because work may have happened. Nothing is ever charged as
//! zero unless it was never started.

use crate::error::{HarnessError, Result};
use crate::model::{ExecutionStatus, FailureKind, GoalExecution, TaskStatus, UsageBasis};
use crate::store::{Harness, compact_now, now_rfc3339, parse_timestamp};

use super::budget::{self, Settlement};
use super::commands::goal_mut;
use super::continuation::Continuation;
use super::{compose, coordination, decide};

/// Bounded execution-attempt history kept per goal.
pub const MAX_EXECUTIONS: usize = 20;

/// Authority to execute one selected task.
#[derive(Clone, Debug, serde::Serialize)]
pub struct ExecutionTicket {
    pub id: String,
    pub goal: String,
    pub task: String,
    pub session: String,
    pub lease_epoch: u64,
    pub reservation: String,
    pub prompt: compose::ContinuationPrompt,
}

/// How an attempt ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Succeeded,
    Failed,
    Interrupted,
}

/// Usage report for `finish`.
#[derive(Clone, Debug)]
pub struct FinishRequest {
    pub execution: String,
    pub outcome: Outcome,
    pub basis: UsageBasis,
    pub input_tokens: u64,
    pub cached_input_tokens: u64,
    pub output_tokens: u64,
    pub model_calls: u64,
    pub attempts: u64,
    pub duration_ms: u64,
    pub note: Option<String>,
}

/// Result of settling an attempt.
#[derive(Clone, Debug, serde::Serialize)]
pub struct FinishReport {
    pub execution: GoalExecution,
    pub task: String,
    pub task_status: String,
    pub usage_entry: Option<String>,
    /// False when the attempt was already terminal (idempotent replay).
    pub settled: bool,
}

/// Prepare and start one execution under the goal's continuation authority.
pub fn begin(h: &Harness, id: &str, tokens: u64, calls: u64) -> Result<ExecutionTicket> {
    if tokens == 0 && calls == 0 {
        return Err(HarnessError::Usage(
            "an execution must reserve tokens or calls".to_owned(),
        ));
    }
    let session = h.ensure_session(None)?;
    let lease = coordination::acquire_lease(h, id)?;
    coordination::authorize_execution(h, id, lease.epoch)?;
    let decision = decide::decide(h, id)?;
    let task = match decision.continuation {
        Continuation::Continue { task, .. } => task,
        other => {
            abandon(h, id);
            return Err(HarnessError::Blocked(other.describe()));
        }
    };
    let prompt = match compose::compose_validated(h, id) {
        Ok(prompt) => prompt,
        Err(error) => {
            abandon(h, id);
            return Err(error);
        }
    };

    let execution_id = h.mutate(|snapshot| {
        let stamp = compact_now();
        let execution_id = snapshot.state.goals.next_tagged_id("X", &stamp);
        let goal = goal_mut(snapshot, id)?;
        goal.executions.push(GoalExecution {
            id: execution_id.clone(),
            task: task.clone(),
            session: session.clone(),
            lease_epoch: lease.epoch,
            task_epoch: 0,
            reservation: None,
            prompt: prompt.id.clone(),
            started_at: now_rfc3339(),
            finished_at: None,
            status: ExecutionStatus::Prepared,
            usage_entry: None,
            note: None,
        });
        if goal.executions.len() > MAX_EXECUTIONS {
            let excess = goal.executions.len() - MAX_EXECUTIONS;
            goal.executions.drain(..excess);
        }
        Ok(execution_id)
    })?;

    let reservation = match h.mutate(|snapshot| {
        let goal = goal_mut(snapshot, id)?;
        let reservation = budget::reserve(
            goal,
            &session,
            tokens,
            calls,
            h.config.goals.reservation_ttl_secs,
        )?;
        let execution = goal
            .executions
            .iter_mut()
            .find(|execution| execution.id == execution_id)
            .ok_or_else(|| HarnessError::State("execution intent disappeared".to_owned()))?;
        execution.reservation = Some(reservation.clone());
        Ok(reservation)
    }) {
        Ok(reservation) => reservation,
        Err(error) => {
            let _ = abandon_prepared(h, id, &execution_id, "budget reservation was refused");
            abandon(h, id);
            return Err(error);
        }
    };

    let started = match crate::tasks::start(h, Some(&task)) {
        Ok(started) => started,
        Err(error) => {
            let _ = abandon_prepared(h, id, &execution_id, "task could not be started");
            abandon(h, id);
            return Err(error);
        }
    };
    h.mutate(|snapshot| {
        let goal = goal_mut(snapshot, id)?;
        if let Some(execution) = goal
            .executions
            .iter_mut()
            .find(|execution| execution.id == execution_id)
        {
            execution.status = ExecutionStatus::Running;
            execution.task_epoch = started.epoch;
        }
        Ok(())
    })?;
    Ok(ExecutionTicket {
        id: execution_id,
        goal: id.to_owned(),
        task,
        session,
        lease_epoch: lease.epoch,
        reservation,
        prompt,
    })
}

fn abandon(h: &Harness, id: &str) {
    // Best effort: leaving a lease behind only delays other sessions until it
    // expires, while failing here would mask the real error.
    let _ = coordination::release_lease(h, id);
}

fn abandon_prepared(h: &Harness, id: &str, execution_id: &str, note: &str) -> Result<()> {
    h.mutate(|snapshot| {
        let goal = goal_mut(snapshot, id)?;
        let Some(execution) = goal
            .executions
            .iter_mut()
            .find(|execution| execution.id == execution_id)
        else {
            return Ok(());
        };
        if let Some(reservation) = execution.reservation.take() {
            goal.usage
                .reservations
                .retain(|entry| entry.id != reservation);
        }
        execution.status = ExecutionStatus::Failed;
        execution.finished_at = Some(now_rfc3339());
        execution.note = Some(note.to_owned());
        Ok(())
    })
}

/// Settle an attempt exactly once and apply its task outcome.
pub fn finish(h: &Harness, id: &str, request: FinishRequest) -> Result<FinishReport> {
    let session = h.ensure_session(None)?;
    let max_entries = h.config.goals.max_usage_entries;
    let (execution, settled) = h.mutate(|snapshot| {
        let goal = goal_mut(snapshot, id)?;
        let position = goal
            .executions
            .iter()
            .position(|execution| execution.id == request.execution)
            .ok_or_else(|| {
                HarnessError::Usage(format!("unknown execution {}", request.execution))
            })?;
        if goal.executions[position].status.is_terminal() {
            return Ok((goal.executions[position].clone(), false));
        }
        if goal.executions[position].session != session {
            return Err(HarnessError::Refused(
                "the execution belongs to another session".to_owned(),
            ));
        }
        let reservation = goal.executions[position].reservation.clone();
        let entry = match reservation {
            Some(reservation) => Some(budget::settle(
                goal,
                &Settlement {
                    reservation: reservation.as_str(),
                    session: session.as_str(),
                    basis: request.basis,
                    input_tokens: request.input_tokens,
                    cached_input_tokens: request.cached_input_tokens,
                    output_tokens: request.output_tokens,
                    model_calls: request.model_calls,
                    attempts: request.attempts,
                    duration_ms: request.duration_ms,
                    note: request.note.as_deref(),
                },
            )?),
            None => None,
        };
        goal.usage.prune_entries(max_entries);
        let execution = &mut goal.executions[position];
        execution.reservation = None;
        execution.usage_entry = entry.as_ref().map(|entry| entry.id.clone());
        execution.finished_at = Some(now_rfc3339());
        execution.status = match request.outcome {
            Outcome::Succeeded => ExecutionStatus::Succeeded,
            Outcome::Failed => ExecutionStatus::Failed,
            Outcome::Interrupted => ExecutionStatus::Interrupted,
        };
        execution.note = request.note.clone();
        Ok((execution.clone(), true))
    })?;

    if settled {
        match request.outcome {
            Outcome::Succeeded => {
                crate::tasks::complete(h, Some(&execution.task))?;
            }
            Outcome::Failed => {
                crate::tasks::fail(
                    h,
                    Some(&execution.task),
                    FailureKind::Test,
                    request.note.as_deref().unwrap_or("goal execution failed"),
                )?;
            }
            Outcome::Interrupted => {}
        }
    } else if execution.status == ExecutionStatus::Succeeded
        && h.snapshot()?
            .tasks
            .by_id(&execution.task)
            .is_some_and(|task| task.status == TaskStatus::InProgress)
    {
        // A crash after settlement but before task completion is retried;
        // task completion is fenced and refuses a non-IN_PROGRESS task.
        crate::tasks::complete(h, Some(&execution.task))?;
    }
    let snapshot = h.snapshot()?;
    let task_status = snapshot
        .tasks
        .by_id(&execution.task)
        .map(|task| task.status.as_str().to_owned())
        .unwrap_or_else(|| "missing".to_owned());
    Ok(FinishReport {
        usage_entry: execution.usage_entry.clone(),
        task: execution.task.clone(),
        task_status,
        execution,
        settled,
    })
}

/// Reconcile attempts whose session or task lease is gone.
///
/// A running attempt charges its full hold as unknown usage because a model
/// may have run; a prepared attempt releases its hold because none did.
pub fn recover(h: &Harness, id: &str) -> Result<Vec<String>> {
    // Existing authoritative task recovery runs first; this only reconciles
    // the goal attempt ledger against the resulting task state.
    h.recover_expired_lease()?;
    h.mutate(|snapshot| {
        let active: Vec<(String, bool)> = snapshot
            .tasks
            .tasks
            .iter()
            .map(|task| {
                let held = task.lease.as_ref().is_some_and(|lease| {
                    parse_timestamp(&lease.expires_at)
                        .is_some_and(|expires| expires > jiff::Timestamp::now())
                });
                (task.id.clone(), held)
            })
            .collect();
        let goal = goal_mut(snapshot, id)?;
        let mut recovered = Vec::new();
        for position in 0..goal.executions.len() {
            let execution = goal.executions[position].clone();
            if execution.status.is_terminal() {
                continue;
            }
            let task_held = active
                .iter()
                .any(|(task, held)| *task == execution.task && *held);
            if task_held {
                continue;
            }
            if let Some(reservation) = execution.reservation.clone() {
                if execution.status == ExecutionStatus::Running {
                    let entry = budget::settle(
                        goal,
                        &Settlement {
                            reservation: reservation.as_str(),
                            session: execution.session.as_str(),
                            basis: UsageBasis::Unknown,
                            input_tokens: 0,
                            cached_input_tokens: 0,
                            output_tokens: 0,
                            model_calls: 1,
                            attempts: 1,
                            duration_ms: 0,
                            note: Some("recovered interrupted execution; usage unknown"),
                        },
                    )?;
                    goal.executions[position].usage_entry = Some(entry.id);
                } else {
                    goal.usage
                        .reservations
                        .retain(|entry| entry.id != reservation);
                }
            }
            let execution = &mut goal.executions[position];
            execution.reservation = None;
            execution.status = ExecutionStatus::Interrupted;
            execution.finished_at = Some(now_rfc3339());
            execution.note = Some("recovered after session or lease loss".to_owned());
            recovered.push(execution.id.clone());
        }
        Ok(recovered)
    })
}
