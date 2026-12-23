//! Multi-session goal coordination: blockers, continuation leases, durable
//! waits, and checkpoints.
//!
//! Leases are exclusive per goal and per session (one continuation authority
//! per session), fenced by a monotonic epoch that survives pause. Wait
//! conditions are satisfied by explicit events, never by polling.

use crate::error::{HarnessError, Result};
use crate::model::{
    BlockerKind, GoalBlocker, GoalCheckpoint, GoalLease, GoalStatus, WaitCondition, WaitKind,
};
use crate::store::{Harness, compact_now, now_rfc3339, parse_timestamp, plus_seconds};

use super::commands::{goal_mut, goal_ref, touch};

/// Record a goal-scoped blocker. Active goals become `Blocked`.
pub fn block(
    h: &Harness,
    id: &str,
    kind: BlockerKind,
    reason: &str,
    requirement: Option<&str>,
) -> Result<String> {
    if reason.trim().is_empty() {
        return Err(HarnessError::Usage(
            "a goal blocker requires a reason".to_owned(),
        ));
    }
    h.mutate_full(|snapshot| {
        let stamp = compact_now();
        let blocker_id = snapshot.state.goals.next_tagged_id("GB", &stamp);
        let goal = goal_mut(snapshot, id)?;
        goal.blockers.push(GoalBlocker {
            id: blocker_id.clone(),
            kind,
            reason: reason.to_owned(),
            requirement: requirement.map(str::to_owned),
            created_at: now_rfc3339(),
            cleared_at: None,
        });
        if matches!(
            goal.status,
            GoalStatus::Active | GoalStatus::Waiting | GoalStatus::Verifying | GoalStatus::Stalled
        ) {
            super::lifecycle::transition(goal, GoalStatus::Blocked, "harness", Some(reason))?;
        }
        touch(goal);
        Ok(blocker_id)
    })
}

/// Clear a blocker by id, requirement, or all. A blocked goal returns to
/// `Waiting`; resuming is explicit.
pub fn unblock(h: &Harness, id: &str, target: &str) -> Result<u32> {
    h.mutate_full(|snapshot| {
        let goal = goal_mut(snapshot, id)?;
        let now = now_rfc3339();
        let mut cleared = 0u32;
        for blocker in &mut goal.blockers {
            if !blocker.is_open() {
                continue;
            }
            if target.is_empty()
                || blocker.id == target
                || blocker.requirement.as_deref() == Some(target)
            {
                blocker.cleared_at = Some(now.clone());
                cleared = cleared.saturating_add(1);
            }
        }
        if cleared > 0
            && goal.status == GoalStatus::Blocked
            && goal.open_blockers().next().is_none()
        {
            super::lifecycle::transition(
                goal,
                GoalStatus::Waiting,
                "harness",
                Some("blocker cleared; resume explicitly"),
            )?;
        }
        touch(goal);
        Ok(cleared)
    })
}

/// Acquire exclusive continuation authority for this session.
pub fn acquire_lease(h: &Harness, id: &str) -> Result<GoalLease> {
    let session = h.ensure_session(None)?;
    let lease_secs = h.config_file.goals.lease_secs;
    h.mutate_full(|snapshot| {
        let now = now_rfc3339();
        let conflicting = snapshot.state.goals.goals.iter().find(|goal| {
            goal.id != id
                && goal.lease.as_ref().is_some_and(|lease| {
                    lease.session == session
                        && parse_timestamp(&lease.expires_at)
                            .is_some_and(|expires| expires > jiff::Timestamp::now())
                })
        });
        if let Some(conflict) = conflicting {
            return Err(HarnessError::Refused(format!(
                "session {session} already holds continuation authority for {}",
                conflict.id
            )));
        }
        let goal = goal_mut(snapshot, id)?;
        if goal.status != GoalStatus::Active {
            return Err(HarnessError::Refused(format!(
                "{} is {}; a lease requires an active goal",
                goal.id,
                goal.status.as_str()
            )));
        }
        if let Some(lease) = &goal.lease
            && lease.session != session
            && parse_timestamp(&lease.expires_at)
                .is_some_and(|expires| expires > jiff::Timestamp::now())
        {
            return Err(HarnessError::Refused(format!(
                "{} is leased by session {}",
                goal.id, lease.session
            )));
        }
        goal.lease_epoch = goal
            .lease_epoch
            .checked_add(1)
            .ok_or_else(|| HarnessError::State("goal lease epoch exhausted".to_owned()))?;
        let lease = GoalLease {
            session: session.clone(),
            acquired_at: now.clone(),
            expires_at: plus_seconds(lease_secs),
            epoch: goal.lease_epoch,
        };
        goal.lease = Some(lease.clone());
        goal.participant(&session, &now).last_seen = now.clone();
        touch(goal);
        Ok(lease)
    })
}

/// Extend this session's lease without changing its fencing epoch.
pub fn renew_lease(h: &Harness, id: &str, epoch: u64) -> Result<GoalLease> {
    let session = h.ensure_session(None)?;
    let lease_secs = h.config_file.goals.lease_secs;
    h.mutate_full(|snapshot| {
        let goal = goal_mut(snapshot, id)?;
        check_lease(goal, &session, epoch)?;
        let Some(lease) = &mut goal.lease else {
            return Err(HarnessError::Refused("no goal lease to renew".to_owned()));
        };
        if lease.session != session {
            return Err(HarnessError::Refused(
                "the goal lease belongs to another session".to_owned(),
            ));
        }
        lease.expires_at = plus_seconds(lease_secs);
        let lease = lease.clone();
        touch(goal);
        Ok(lease)
    })
}

/// Release this session's lease.
pub fn release_lease(h: &Harness, id: &str, epoch: u64) -> Result<()> {
    let session = h.ensure_session(None)?;
    h.mutate_full(|snapshot| {
        let goal = goal_mut(snapshot, id)?;
        check_lease(goal, &session, epoch)?;
        goal.lease = None;
        touch(goal);
        Ok(())
    })
}

/// Fence an execution attempt: the lease epoch must still be current and the
/// goal still active. Call immediately before starting work.
pub fn authorize_execution(h: &Harness, id: &str, epoch: u64) -> Result<()> {
    let session = h.ensure_session(None)?;
    h.mutate_full(|snapshot| {
        let goal = goal_ref(snapshot, id)?;
        check_lease(goal, &session, epoch)
    })
}

fn check_lease(goal: &crate::model::Goal, session: &str, epoch: u64) -> Result<()> {
    if goal.status == GoalStatus::Active
        && goal.lease.as_ref().is_some_and(|lease| {
            lease.session == session
                && lease.epoch == epoch
                && parse_timestamp(&lease.expires_at)
                    .is_some_and(|expires| expires > jiff::Timestamp::now())
        })
    {
        Ok(())
    } else {
        Err(HarnessError::Refused(format!(
            "stale or unauthorized goal lease epoch {epoch}"
        )))
    }
}

/// Add a durable wait condition, deduplicated by kind and target.
pub fn add_wait(
    h: &Harness,
    id: &str,
    kind: WaitKind,
    target: &str,
    reason: &str,
    deadline_secs: Option<u64>,
) -> Result<String> {
    if target.trim().is_empty() {
        return Err(HarnessError::Usage(
            "a wait condition requires a target".to_owned(),
        ));
    }
    h.mutate_full(|snapshot| {
        if let Some(existing) = goal_ref(snapshot, id)?
            .waits
            .iter()
            .find(|wait| wait.is_open() && wait.kind == kind && wait.target == target)
        {
            return Ok(existing.id.clone());
        }
        let stamp = compact_now();
        let wait_id = snapshot.state.goals.next_tagged_id("W", &stamp);
        let now = now_rfc3339();
        let goal = goal_mut(snapshot, id)?;
        goal.waits.push(WaitCondition {
            id: wait_id.clone(),
            kind,
            target: target.to_owned(),
            reason: reason.to_owned(),
            created_at: now.clone(),
            deadline: deadline_secs.map(plus_seconds),
            satisfied_at: None,
            satisfied_by: None,
        });
        if goal.status == GoalStatus::Active {
            super::lifecycle::transition(goal, GoalStatus::Waiting, "harness", Some(reason))?;
        }
        touch(goal);
        Ok(wait_id)
    })
}

/// Satisfy a wait by id or target. Replaying the same event is a no-op.
pub fn wake(h: &Harness, id: &str, target: &str, event: &str) -> Result<bool> {
    h.mutate_full(|snapshot| {
        let goal = goal_mut(snapshot, id)?;
        let now = now_rfc3339();
        let mut satisfied = false;
        for wait in &mut goal.waits {
            if wait.is_open() && (wait.id == target || wait.target == target) {
                wait.satisfied_at = Some(now.clone());
                wait.satisfied_by = Some(event.to_owned());
                satisfied = true;
                break;
            }
        }
        if satisfied
            && goal.status == GoalStatus::Waiting
            && goal.open_waits().next().is_none()
            && goal.authorized_by.is_some()
        {
            super::lifecycle::transition(
                goal,
                GoalStatus::Active,
                "harness",
                Some("all wait conditions satisfied"),
            )?;
        }
        touch(goal);
        Ok(satisfied)
    })
}

/// Record a durable checkpoint before handoff or compaction.
pub fn checkpoint(h: &Harness, id: &str, summary: &str, epoch: u64) -> Result<GoalCheckpoint> {
    let (session, _) = h.current_identity()?.ok_or_else(|| {
        HarnessError::Refused("acquire the goal lease before checkpointing".to_owned())
    })?;
    let records = crate::evidence::load_all(h)?;
    let max = h.config_file.goals.max_checkpoints;
    h.mutate_full(|snapshot| {
        let goal = goal_ref(snapshot, id)?;
        check_lease(goal, &session, epoch)?;
        let fingerprint = super::progress::fingerprint(snapshot, goal, &records);
        let completed_tasks = snapshot
            .tasks
            .tasks
            .iter()
            .filter(|task| {
                goal.requirements.contains(&task.requirement)
                    && task.status == crate::model::TaskStatus::Verified
            })
            .map(|task| task.id.clone())
            .collect();
        let open_blockers = goal
            .open_blockers()
            .map(|blocker| blocker.id.clone())
            .collect();
        let stamp = compact_now();
        let checkpoint_id = snapshot.state.goals.next_tagged_id("CP", &stamp);
        let goal = goal_mut(snapshot, id)?;
        let checkpoint = GoalCheckpoint {
            id: checkpoint_id,
            session,
            summary: summary.to_owned(),
            status: goal.status,
            fingerprint,
            completed_tasks,
            open_blockers,
            created_at: now_rfc3339(),
        };
        goal.checkpoints.push(checkpoint.clone());
        if goal.checkpoints.len() > max {
            let excess = goal.checkpoints.len() - max;
            goal.checkpoints.drain(..excess);
        }
        touch(goal);
        Ok(checkpoint)
    })
}
