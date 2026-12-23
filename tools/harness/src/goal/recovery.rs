//! Execution recovery, abort after conclusive pre-execution refusal, and
//! bounded-history pruning that never drops active attempts.

use crate::error::Result;
use crate::model::{ExecutionStatus, FailureKind, GoalExecution, TaskStatus, UsageBasis};
use crate::store::{Harness, now_rfc3339, parse_timestamp};

use super::budget::{self, Settlement};
use super::commands::goal_mut;
use super::execute::MAX_EXECUTIONS;

pub(super) fn prune_executions(executions: &mut Vec<GoalExecution>) {
    while executions.len() > MAX_EXECUTIONS {
        let Some(position) = executions
            .iter()
            .position(|execution| execution.status.is_terminal())
        else {
            break;
        };
        executions.remove(position);
    }
}

/// Release a hold after a conclusively pre-execution failure and record the
/// task failure. Never called when a process may have run.
pub(super) fn abort(h: &Harness, id: &str, execution_id: &str, note: &str) -> Result<()> {
    let task = h.mutate_full(|snapshot| {
        let goal = goal_mut(snapshot, id)?;
        let Some(position) = goal
            .executions
            .iter()
            .position(|execution| execution.id == execution_id)
        else {
            return Ok(None);
        };
        if goal.executions[position].status.is_terminal() {
            return Ok(None);
        }
        if let Some(reservation) = goal.executions[position].reservation.take() {
            goal.usage
                .reservations
                .retain(|entry| entry.id != reservation);
        }
        let execution = &mut goal.executions[position];
        execution.status = ExecutionStatus::Failed;
        execution.finished_at = Some(now_rfc3339());
        execution.note = Some(note.to_owned());
        Ok(Some(execution.task.clone()))
    })?;
    if let Some(task) = task {
        let started = h
            .snapshot_full()?
            .tasks
            .by_id(&task)
            .is_some_and(|task| task.status == TaskStatus::InProgress);
        if started {
            let _ = crate::tasks::fail(h, Some(&task), FailureKind::Infrastructure, note);
        }
    }
    Ok(())
}

/// Settle an attempt exactly once and apply its task outcome.
pub fn recover(h: &Harness, id: &str) -> Result<Vec<String>> {
    // Existing authoritative task recovery runs first; this only reconciles
    // the goal attempt ledger against the resulting task state.
    h.recover_expired_lease()?;
    h.mutate_full(|snapshot| {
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

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::*;

    fn execution(id: &str, status: ExecutionStatus) -> GoalExecution {
        GoalExecution {
            id: id.to_owned(),
            task: "T".to_owned(),
            session: "S".to_owned(),
            lease_epoch: 0,
            task_epoch: 0,
            reservation: None,
            prompt: "P".to_owned(),
            started_at: String::new(),
            finished_at: None,
            status,
            usage_entry: None,
            note: None,
        }
    }

    #[test]
    fn pruning_never_drops_active_attempts() {
        let mut executions: Vec<GoalExecution> = (0..MAX_EXECUTIONS)
            .map(|index| execution(&format!("X-{index}"), ExecutionStatus::Failed))
            .collect();
        executions.push(execution("X-active", ExecutionStatus::Running));
        prune_executions(&mut executions);
        assert_eq!(executions.len(), MAX_EXECUTIONS);
        assert!(executions.iter().any(|entry| entry.id == "X-active"));
        assert!(!executions.iter().any(|entry| entry.id == "X-0"));
    }
}
