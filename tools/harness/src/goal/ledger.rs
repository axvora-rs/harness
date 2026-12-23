//! Budget use cases: reserve, settle, and explicitly increase limits.

use crate::error::Result;
use crate::model::{Goal, UsageBasis, UsageEntry};
use crate::store::Harness;

use super::budget::{self, Settlement};
use super::commands::{goal_mut, touch};
use super::lifecycle;

/// One usage report from a runtime adapter.
#[derive(Clone, Debug)]
pub struct Charge {
    pub reservation: String,
    pub basis: UsageBasis,
    pub input_tokens: u64,
    pub cached_input_tokens: u64,
    pub output_tokens: u64,
    pub model_calls: u64,
    pub attempts: u64,
    pub duration_ms: u64,
    pub note: Option<String>,
}

/// Hold budget before a model call.
pub fn reserve(h: &Harness, id: &str, tokens: u64, calls: u64) -> Result<String> {
    let session = h.ensure_session(None)?;
    let ttl = h.config_file.goals.reservation_ttl_secs;
    h.mutate_full(|snapshot| {
        let goal = goal_mut(snapshot, id)?;
        let reservation = budget::reserve(goal, &session, tokens, calls, ttl)?;
        touch(goal);
        Ok(reservation)
    })
}

/// Settle a reservation exactly once and bound stored entries.
pub fn settle(h: &Harness, id: &str, charge: Charge) -> Result<UsageEntry> {
    let session = h.ensure_session(None)?;
    let max_entries = h.config_file.goals.max_usage_entries;
    h.mutate_full(|snapshot| {
        let goal = goal_mut(snapshot, id)?;
        let entry = budget::settle(
            goal,
            &Settlement {
                reservation: &charge.reservation,
                session: &session,
                basis: charge.basis,
                input_tokens: charge.input_tokens,
                cached_input_tokens: charge.cached_input_tokens,
                output_tokens: charge.output_tokens,
                model_calls: charge.model_calls,
                attempts: charge.attempts,
                duration_ms: charge.duration_ms,
                note: charge.note.as_deref(),
            },
        )?;
        goal.usage.prune_entries(max_entries);
        if goal.status == crate::model::GoalStatus::Active && goal.is_budget_exhausted() {
            lifecycle::transition(
                goal,
                crate::model::GoalStatus::BudgetLimited,
                "harness",
                Some("budget exhausted by settled usage"),
            )?;
        }
        touch(goal);
        Ok(entry)
    })
}

/// Explicitly raise limits. This is the only path that advances the budget
/// revision, so it is the only path that can unblock a budget-limited goal.
pub fn increase(
    h: &Harness,
    id: &str,
    actor: &str,
    tokens: u64,
    calls: u64,
    attempts: u64,
    seconds: u64,
) -> Result<Goal> {
    h.mutate_full(|snapshot| {
        let goal = goal_mut(snapshot, id)?;
        budget::increase(goal, actor, tokens, calls, attempts, seconds)?;
        Ok(goal.clone())
    })
}
