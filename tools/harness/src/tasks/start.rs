use jiff::Timestamp;

use crate::error::{HarnessError, Result};
use crate::graph;
use crate::model::{Failure, FailureKind, TaskStatus};
use crate::store::{Harness, now_rfc3339, parse_timestamp, plus_seconds};

use super::{clear_active, lease_expired, require_lease, resolve_active, transition};

/// Outcome of starting a task.
#[derive(Debug)]
pub struct StartOutcome {
    pub task: String,
    pub status: TaskStatus,
    pub resumed: bool,
    /// Fencing epoch of the acquired/kept lease (0 when none was acquired).
    pub epoch: u64,
}

/// Issue a fresh lease with the next fencing epoch for this task.
fn issue_lease(
    task: &mut crate::model::Task,
    session: &str,
    now: &jiff::Timestamp,
    expires_at: String,
) -> u64 {
    task.lease_counter = task.lease_counter.saturating_add(1);
    let epoch = task.lease_counter;
    task.lease = Some(crate::model::Lease {
        session: session.to_owned(),
        acquired_at: now.to_string(),
        expires_at,
        worktree_path: None,
        epoch,
    });
    epoch
}

/// Acquire a task lease and move it to `IN_PROGRESS`.
pub fn start(h: &Harness, task_id: Option<&str>) -> Result<StartOutcome> {
    let requirements = h.requirements()?;
    let session = h.ensure_session(None)?;
    let outcome = h.mutate_full(|snapshot| {
        graph::refresh_readiness(&mut snapshot.tasks);
        let completed = snapshot
            .state
            .completed_by_session
            .get(&session)
            .copied()
            .unwrap_or(snapshot.state.tasks_completed_this_session);
        if completed >= h.config.execution.max_tasks_per_session {
            return Err(HarnessError::Budget(format!(
                "session budget of {} completed tasks reached; write a handoff",
                h.config.execution.max_tasks_per_session
            )));
        }
        let id = match task_id {
            Some(id) => id.to_owned(),
            None => graph::next_ready(&snapshot.tasks, &requirements)
                .map(|task| task.id.clone())
                .ok_or_else(|| HarnessError::Blocked("no ready task".to_owned()))?,
        };
        let deps_ok = snapshot
            .tasks
            .by_id(&id)
            .is_some_and(|task| graph::dependencies_satisfied(task, &snapshot.tasks));
        let now = Timestamp::now();
        let expires = plus_seconds(h.config.execution.lease_secs);
        let max_attempts = h.config.execution.max_attempts;
        let task = snapshot
            .tasks
            .by_id_mut(&id)
            .ok_or_else(|| HarnessError::Usage(format!("unknown task {id}")))?;

        if task.status == TaskStatus::InProgress {
            let owned = task.lease.as_ref().is_some_and(|lease| {
                lease.session == session
                    && parse_timestamp(&lease.expires_at)
                        .is_some_and(|expires| expires > Timestamp::now())
            });
            if owned || lease_expired(task, &snapshot.state) {
                let epoch = if task.lease.is_none() || lease_expired(task, &snapshot.state) {
                    let issued = issue_lease(task, &session, &now, expires.clone());
                    if task.execution_uncertain {
                        task.execution_uncertain = false;
                        task.notes.push(format!(
                            "uncertain interrupted outcome acknowledged explicitly at {}",
                            now_rfc3339()
                        ));
                    }
                    issued
                } else {
                    task.lease.as_ref().map(|lease| lease.epoch).unwrap_or(0)
                };
                task.owner = Some(session.clone());
                snapshot.state.active_task = Some(id.clone());
                snapshot
                    .state
                    .active_tasks
                    .insert(session.clone(), id.clone());
                return Ok(StartOutcome {
                    task: id,
                    status: TaskStatus::InProgress,
                    resumed: true,
                    epoch,
                });
            }
            return Err(HarnessError::Blocked(format!(
                "{} is leased by another session",
                task.id
            )));
        }

        match task.status {
            TaskStatus::Ready => {
                if task.execution_uncertain {
                    // Only reachable via explicit id (next_ready skips
                    // uncertain tasks): acknowledge by clearing the flag.
                    task.execution_uncertain = false;
                    task.notes.push(format!(
                        "uncertain interrupted outcome acknowledged explicitly at {}",
                        now_rfc3339()
                    ));
                }
            }
            TaskStatus::Pending if deps_ok => transition(task, TaskStatus::Ready)?,
            TaskStatus::Pending => {
                return Err(HarnessError::Blocked(format!(
                    "{} waits on unverified dependencies",
                    task.id
                )));
            }
            TaskStatus::Blocked => {
                return Err(HarnessError::Blocked(format!(
                    "{} is blocked; clear its blocker first",
                    task.id
                )));
            }
            TaskStatus::Failed => {
                return Err(HarnessError::Blocked(format!(
                    "{} failed; run `harness task retry {}`",
                    task.id, task.id
                )));
            }
            TaskStatus::Verified => {
                return Err(HarnessError::Refused(format!(
                    "{} is already verified",
                    task.id
                )));
            }
            other => {
                return Err(HarnessError::Refused(format!(
                    "{} is {}; continue with review or verify",
                    task.id,
                    other.as_str()
                )));
            }
        }

        if task.attempts >= max_attempts {
            let failure = Failure {
                at: now_rfc3339(),
                kind: FailureKind::Resource,
                message: format!("attempt budget of {max_attempts} exhausted"),
                evidence: Vec::new(),
            };
            task.last_failure = Some(failure);
            transition(task, TaskStatus::Failed)?;
            task.owner = None;
            task.lease = None;
            clear_active(snapshot, &session, &id);
            return Ok(StartOutcome {
                task: id,
                status: TaskStatus::Failed,
                resumed: false,
                epoch: 0,
            });
        }

        transition(task, TaskStatus::InProgress)?;
        task.attempts += 1;
        task.owner = Some(session.clone());
        let epoch = issue_lease(task, &session, &now, expires);
        snapshot.state.active_task = Some(id.clone());
        snapshot
            .state
            .active_tasks
            .insert(session.clone(), id.clone());
        Ok(StartOutcome {
            task: id,
            status: TaskStatus::InProgress,
            resumed: false,
            epoch,
        })
    })?;
    if outcome.status == TaskStatus::Failed {
        return Err(HarnessError::Blocked(format!(
            "{} exhausted its attempt budget; classify the failure and retry explicitly",
            outcome.task
        )));
    }
    Ok(outcome)
}

/// Release this session's lease and return the task to the ready queue.
pub fn release(h: &Harness, task_id: Option<&str>) -> Result<String> {
    release_fenced(h, task_id, None)
}

/// Release only while the supplied lease epoch is current.
pub fn release_fenced(h: &Harness, task_id: Option<&str>, epoch: Option<u64>) -> Result<String> {
    let session = h.ensure_session(None)?;
    h.mutate_full(|snapshot| {
        let id = resolve_active(snapshot, task_id, &session)?;
        let task = snapshot
            .tasks
            .by_id_mut(&id)
            .ok_or_else(|| HarnessError::Usage(format!("unknown task {id}")))?;
        let owned = task
            .lease
            .as_ref()
            .is_some_and(|lease| lease.session == session);
        if !owned {
            return Err(HarnessError::Blocked(format!(
                "{id} is not leased by this session"
            )));
        }
        if task.status != TaskStatus::InProgress {
            return Err(HarnessError::Refused(format!(
                "{id} is {}; only IN_PROGRESS tasks can be released",
                task.status.as_str()
            )));
        }
        require_lease(task, &session, epoch)?;
        transition(task, TaskStatus::Ready)?;
        task.lease = None;
        task.owner = None;
        clear_active(snapshot, &session, &id);
        Ok(id)
    })
}
