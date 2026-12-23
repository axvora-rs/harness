//! Dependency-aware task orchestration and lifecycle transitions.

use jiff::Timestamp;

use crate::error::{HarnessError, Result};
use crate::model::{Requirement, Task, TaskStatus};
use crate::store::{EngineSnapshot, now_rfc3339, parse_timestamp, sha256_hex};

/// Task id derived from a requirement id.
pub fn task_id(requirement_id: &str) -> String {
    format!("T-{requirement_id}")
}

pub(super) fn transition(task: &mut Task, next: TaskStatus) -> Result<()> {
    if !task.status.can_transition_to(next) {
        return Err(HarnessError::Refused(format!(
            "{} cannot transition from {} to {}",
            task.id,
            task.status.as_str(),
            next.as_str()
        )));
    }
    task.status = next;
    task.updated_at = now_rfc3339();
    Ok(())
}

/// Resolve an explicitly requested task or the active task.
pub fn resolve_active(
    snapshot: &EngineSnapshot,
    requested: Option<&str>,
    session: &str,
) -> Result<String> {
    let active = requested
        .map(str::to_owned)
        .or_else(|| snapshot.state.active_tasks.get(session).cloned())
        .ok_or_else(|| {
            HarnessError::Usage(
                "no task specified and no active task; pass a task id or run `harness next`"
                    .to_owned(),
            )
        })?;
    if let Some(task) = snapshot.tasks.by_id(&active)
        && task.owner.as_deref().is_some_and(|owner| owner != session)
        && task.status == TaskStatus::InProgress
    {
        return Err(HarnessError::Blocked(format!(
            "{} is leased by another session",
            task.id
        )));
    }
    Ok(active)
}

pub(super) fn clear_active(snapshot: &mut EngineSnapshot, session: &str, task: &str) {
    if snapshot
        .state
        .active_tasks
        .get(session)
        .is_some_and(|active| active == task)
    {
        snapshot.state.active_tasks.remove(session);
    }
    if snapshot.state.active_task.as_deref() == Some(task) {
        snapshot.state.active_task = None;
    }
}

pub(super) fn lease_expired(task: &Task, state: &crate::model::StateFile) -> bool {
    task.lease.as_ref().is_none_or(|lease| {
        !state.sessions.values().any(|s| s.id == lease.session)
            || parse_timestamp(&lease.expires_at).is_none_or(|expires| expires <= Timestamp::now())
    })
}

fn require_lease(task: &Task, session: &str, epoch: Option<u64>) -> Result<()> {
    let valid = task.lease.as_ref().is_some_and(|lease| {
        lease.session == session
            && epoch.is_none_or(|epoch| lease.epoch == epoch)
            && parse_timestamp(&lease.expires_at).is_some_and(|expires| expires > Timestamp::now())
    });
    if !valid {
        return Err(HarnessError::Blocked(format!(
            "{} lease expired or fencing epoch changed; acquire it again",
            task.id
        )));
    }
    Ok(())
}

/// Requirement content hash used for weakening detection.
pub fn requirement_hash(requirement: &Requirement) -> Result<String> {
    let bytes = serde_json::to_vec(requirement)?;
    Ok(sha256_hex(&bytes))
}

mod recover;
mod start;
mod sync;
mod verify;

pub use recover::{block, counts, fail, heartbeat, priority_of, retry, show, unblock};
pub use start::{StartOutcome, release, release_fenced, start};
pub use sync::{SyncReport, sync};
pub use verify::{
    GateReport, VerifyReport, complete, complete_fenced, review_by_session, review_outcome, verify,
};
