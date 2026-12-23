//! Decision, verification, and completion use cases.
//!
//! A decision is computed and recorded inside one snapshot transaction, so a
//! concurrent pause or lease change cannot interleave between reading state
//! and recording a round. Deciding never calls a model.

use crate::error::{HarnessError, Result};
use crate::evidence;
use crate::model::{Goal, GoalStatus, MessageKind};
use crate::store::Harness;

use super::commands::{goal_mut, goal_ref, touch};
use super::completion::{self, CompletionReport};
use super::continuation::{self, Continuation, Request};
use super::progress::{self, BreakerReason, ProgressClass, RoundOutcome};
use super::{budget, lifecycle};

/// Result of one continuation decision.
#[derive(Clone, Debug)]
pub struct DecisionReport {
    pub goal: Goal,
    pub continuation: Continuation,
    pub progress: Option<ProgressClass>,
    pub breaker: Option<BreakerReason>,
}

/// Evaluate whether this session should continue the goal.
pub fn decide(h: &Harness, id: &str) -> Result<DecisionReport> {
    let session = h.ensure_session(None)?;
    let config = h.config_file.goals.clone();
    h.mutate_full(|snapshot| {
        let goal = goal_ref(snapshot, id)?.clone();
        let now = crate::store::now_rfc3339();
        let pending_interaction = pending_interaction(snapshot, &session);
        let mut decision = continuation::decide(Request {
            goal: &goal,
            snapshot,
            session: &session,
            config: &config,
            pending_interaction,
        });
        let records = evidence::load_all(h)?;
        let fingerprint = progress::fingerprint(snapshot, &goal, &records);
        let round = match &decision {
            Continuation::Continue { .. } => Some(RoundOutcome::Continued),
            // Verifying is actionable work; if it fails to advance, it
            // counts as no progress like any other round.
            Continuation::Verify => Some(RoundOutcome::Continued),
            Continuation::Wait { .. } => Some(RoundOutcome::Waited),
            Continuation::Stop { .. } => None,
        };
        let goal = goal_mut(snapshot, id)?;
        budget::release_expired(goal, &now);
        let progress = round.map(|outcome| progress::record(goal, &fingerprint, outcome));
        let breaker = progress::breaker(goal, &config);
        if let Some(reason) = breaker
            && goal.status == GoalStatus::Active
        {
            lifecycle::transition(
                goal,
                GoalStatus::Stalled,
                "harness",
                Some(&format!("circuit breaker open: {}", reason.as_str())),
            )?;
            decision = Continuation::Stop {
                reason: continuation::StopReason::Stalled,
                detail: format!("circuit breaker open: {}", reason.as_str()),
            };
        } else if matches!(
            decision,
            Continuation::Stop {
                reason: continuation::StopReason::BudgetExhausted,
                ..
            }
        ) && goal.status == GoalStatus::Active
        {
            lifecycle::transition(
                goal,
                GoalStatus::BudgetLimited,
                "harness",
                Some("budget exhausted"),
            )?;
        } else if decision == Continuation::Verify && goal.status == GoalStatus::Active {
            lifecycle::transition(
                goal,
                GoalStatus::Verifying,
                "harness",
                Some("all requirement tasks are verified"),
            )?;
        }
        touch(goal);
        Ok(DecisionReport {
            goal: goal.clone(),
            continuation: decision,
            progress,
            breaker,
        })
    })
}

/// Unread request or decision mail counts as pending interaction.
fn pending_interaction(snapshot: &crate::store::EngineSnapshot, session: &str) -> bool {
    let agent = snapshot
        .state
        .sessions
        .values()
        .find(|entry| entry.id == session)
        .and_then(|entry| entry.agent.clone())
        .unwrap_or_default();
    snapshot
        .state
        .collaboration
        .pending_for(session, &agent)
        .iter()
        .any(|pending| {
            !pending.read
                && matches!(
                    pending.message.kind,
                    MessageKind::Request | MessageKind::Decision
                )
        })
}

/// Run the deterministic completion audit for one goal.
pub fn verify(h: &Harness, id: &str) -> Result<CompletionReport> {
    let snapshot = h.snapshot_full()?;
    let goal = goal_ref(&snapshot, id)?.clone();
    completion::evaluate(h, &goal, &snapshot)
}

/// Complete a goal only after a fresh, fully passing audit.
///
/// The audit runs outside the lock; the commit is fenced on `updated_at` so a
/// concurrent revision cannot be completed with stale evidence.
pub fn complete(h: &Harness, id: &str, actor: &str) -> Result<CompletionReport> {
    let snapshot = h.snapshot_full()?;
    let goal = goal_ref(&snapshot, id)?.clone();
    if goal.status != GoalStatus::Verifying {
        return Err(HarnessError::Refused(format!(
            "{} is {}; run `goal verify` and move it to verifying first",
            goal.id,
            goal.status.as_str()
        )));
    }
    let report = completion::evaluate(h, &goal, &snapshot)?;
    if !report.complete {
        return Err(HarnessError::Refused(format!(
            "{} is not complete: {}",
            goal.id,
            report.describe()
        )));
    }
    let expected = goal.updated_at.clone();
    h.mutate_full(|snapshot| {
        let goal = goal_mut(snapshot, id)?;
        if goal.updated_at != expected {
            return Err(HarnessError::Refused(format!(
                "{} changed during the completion audit; re-run verify",
                goal.id
            )));
        }
        completion::claim(goal, &report, actor)?;
        lifecycle::transition(
            goal,
            GoalStatus::Completed,
            actor,
            Some("acceptance criteria verified with fresh evidence"),
        )
    })?;
    Ok(report)
}
