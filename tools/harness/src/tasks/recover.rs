use crate::error::{HarnessError, Result};
use crate::graph;
use crate::model::{
    Blocker, BlockerKind, Failure, FailureKind, Priority, Requirement, Task, TaskStatus, TasksFile,
    VerificationStatus,
};
use crate::store::plus_seconds;
use crate::store::{Harness, compact_now, now_rfc3339};

use super::{clear_active, resolve_active};

/// Record a failure for a task.
pub fn fail(
    h: &Harness,
    task_id: Option<&str>,
    kind: FailureKind,
    message: &str,
) -> Result<String> {
    let session = h.ensure_session(None)?;
    h.mutate_full(|snapshot| {
        let id = resolve_active(snapshot, task_id, &session)?;
        let task = snapshot
            .tasks
            .by_id_mut(&id)
            .ok_or_else(|| HarnessError::Usage(format!("unknown task {id}")))?;
        if task.status.can_transition_to(TaskStatus::Failed) {
            task.status = TaskStatus::Failed;
        } else {
            return Err(HarnessError::Refused(format!(
                "{} cannot fail from {}",
                id,
                task.status.as_str()
            )));
        }
        task.lease = None;
        task.verification_status = VerificationStatus::Failed;
        task.last_failure = Some(Failure {
            at: now_rfc3339(),
            kind,
            message: message.to_owned(),
            evidence: Vec::new(),
        });
        task.updated_at = now_rfc3339();
        clear_active(snapshot, &session, &id);
        Ok(id)
    })
}

/// Block a task and record a structured blocker.
pub fn block(
    h: &Harness,
    task_id: Option<&str>,
    kind: BlockerKind,
    reason: &str,
) -> Result<String> {
    let session = h.ensure_session(None)?;
    h.mutate_full(|snapshot| {
        let id = resolve_active(snapshot, task_id, &session)?;
        let task = snapshot
            .tasks
            .by_id_mut(&id)
            .ok_or_else(|| HarnessError::Usage(format!("unknown task {id}")))?;
        if task.status.can_transition_to(TaskStatus::Blocked) {
            task.status = TaskStatus::Blocked;
        } else {
            return Err(HarnessError::Refused(format!(
                "{} cannot be blocked from {}",
                id,
                task.status.as_str()
            )));
        }
        task.lease = None;
        task.updated_at = now_rfc3339();
        let blocker_id = format!(
            "B-{}-{}",
            compact_now(),
            snapshot.blockers.blockers.len() + 1
        );
        snapshot.blockers.blockers.push(Blocker {
            id: blocker_id.clone(),
            task: Some(id.clone()),
            kind,
            reason: reason.to_owned(),
            created_at: now_rfc3339(),
            cleared_at: None,
        });
        clear_active(snapshot, &session, &id);
        Ok(blocker_id)
    })
}

/// Clear a blocker by blocker id or by task id.
pub fn unblock(h: &Harness, target: &str) -> Result<Vec<String>> {
    h.mutate_full(|snapshot| {
        let mut cleared = Vec::new();
        let now = now_rfc3339();
        for blocker in &mut snapshot.blockers.blockers {
            if blocker.cleared_at.is_some() {
                continue;
            }
            if blocker.id == target || blocker.task.as_deref() == Some(target) {
                blocker.cleared_at = Some(now.clone());
                cleared.push(blocker.id.clone());
            }
        }
        if cleared.is_empty() {
            return Err(HarnessError::Usage(format!(
                "no open blocker matches {target}"
            )));
        }
        if let Some(task) = snapshot.tasks.by_id_mut(target) {
            if task.status == TaskStatus::Blocked
                && task.status.can_transition_to(TaskStatus::Pending)
            {
                task.status = TaskStatus::Pending;
                task.notes.push(format!("unblocked at {now}"));
                task.updated_at = now.clone();
            }
        } else {
            let task_ids: Vec<String> = snapshot
                .blockers
                .blockers
                .iter()
                .filter(|blocker| cleared.contains(&blocker.id))
                .filter_map(|blocker| blocker.task.clone())
                .collect();
            for task_id in task_ids {
                if let Some(task) = snapshot.tasks.by_id_mut(&task_id)
                    && task.status == TaskStatus::Blocked
                {
                    task.status = TaskStatus::Pending;
                    task.notes.push(format!("unblocked at {now}"));
                    task.updated_at = now.clone();
                }
            }
        }
        graph::refresh_readiness(&mut snapshot.tasks);
        Ok(cleared)
    })
}

/// Retry a failed task.
pub fn retry(h: &Harness, task_id: Option<&str>, reset_attempts: bool) -> Result<String> {
    let session = h.ensure_session(None)?;
    h.mutate_full(|snapshot| {
        let id = task_id
            .map(str::to_owned)
            .or_else(|| snapshot.state.active_tasks.get(&session).cloned())
            .ok_or_else(|| HarnessError::Usage("task id required".to_owned()))?;
        let task = snapshot
            .tasks
            .by_id_mut(&id)
            .ok_or_else(|| HarnessError::Usage(format!("unknown task {id}")))?;
        if task.status != TaskStatus::Failed {
            return Err(HarnessError::Refused(format!(
                "{} is {}; only FAILED tasks can be retried",
                id,
                task.status.as_str()
            )));
        }
        if task.attempts >= task.max_attempts && !reset_attempts {
            return Err(HarnessError::Refused(format!(
                "{} exhausted {} attempts; pass --reset to start a new budget",
                id, task.attempts
            )));
        }
        if reset_attempts {
            task.attempts = 0;
            task.notes.push(format!(
                "attempt budget reset explicitly at {}",
                now_rfc3339()
            ));
        }
        task.status = TaskStatus::Pending;
        task.owner = None;
        task.lease = None;
        task.execution_uncertain = false;
        task.verification_status = VerificationStatus::Unverified;
        task.updated_at = now_rfc3339();
        graph::refresh_readiness(&mut snapshot.tasks);
        Ok(id)
    })
}

/// Renew the caller's lease on a task (heartbeat). Returns the fencing
/// epoch. Fails closed when the lease was lost (expired or taken over):
/// a stale worker must stop instead of committing later.
pub fn heartbeat(h: &Harness, task_id: Option<&str>) -> Result<u64> {
    let session = h.ensure_session(None)?;
    let expires = plus_seconds(h.config.execution.lease_secs);
    h.mutate_full(|snapshot| {
        let id = super::resolve_active(snapshot, task_id, &session)?;
        let task = snapshot
            .tasks
            .by_id_mut(&id)
            .ok_or_else(|| HarnessError::Usage(format!("unknown task {id}")))?;
        let lease = task
            .lease
            .as_mut()
            .filter(|lease| lease.session == session)
            .ok_or_else(|| HarnessError::Refused(format!("{id} lease lost; stop working on it")))?;
        if crate::store::parse_timestamp(&lease.expires_at)
            .is_none_or(|expires_at| expires_at <= jiff::Timestamp::now())
        {
            return Err(HarnessError::Refused(format!(
                "{id} lease expired; stop working on it"
            )));
        }
        lease.expires_at = expires;
        task.updated_at = now_rfc3339();
        Ok(lease.epoch)
    })
}

/// Load one task.
pub fn show(h: &Harness, id: &str) -> Result<Task> {
    h.snapshot_full()?
        .tasks
        .by_id(id)
        .cloned()
        .ok_or_else(|| HarnessError::Usage(format!("unknown task {id}")))
}

/// Task summary grouped by status.
pub fn counts(tasks: &TasksFile) -> std::collections::BTreeMap<String, usize> {
    graph::status_counts(tasks)
}

/// Priority of a requirement (used when creating tasks elsewhere).
pub fn priority_of(requirement: &Requirement) -> Priority {
    requirement.priority
}
