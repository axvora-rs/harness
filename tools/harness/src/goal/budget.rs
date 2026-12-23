//! Atomic goal budget reservations and usage settlement.
//!
//! All mutations run inside the harness snapshot transaction, so concurrent
//! sessions serialize on one lock and can never overspend a shared goal
//! budget. A call reserves before it runs; settlement is idempotent per
//! reservation. Measured usage is recorded in full even when it exceeds the
//! hold, because the tokens were really spent; unknown usage is charged from
//! its hold and is never treated as zero.

use crate::error::{HarnessError, Result};
use crate::model::{BudgetReservation, Goal, UsageBasis, UsageEntry};
use crate::store::{compact_now, now_rfc3339, plus_seconds};

/// Usage reported for one completed model call.
#[derive(Clone, Debug)]
pub struct Settlement<'a> {
    pub reservation: &'a str,
    pub session: &'a str,
    pub basis: UsageBasis,
    pub input_tokens: u64,
    pub cached_input_tokens: u64,
    pub output_tokens: u64,
    pub model_calls: u64,
    pub attempts: u64,
    pub duration_ms: u64,
    pub note: Option<&'a str>,
}

/// Drop expired holds. Expiry releases capacity; it never erases usage.
pub fn release_expired(goal: &mut Goal, now: &str) -> u32 {
    let before = goal.usage.reservations.len();
    goal.usage
        .reservations
        .retain(|reservation| !reservation.is_expired(now));
    (before - goal.usage.reservations.len()) as u32
}

/// Reserve budget before a model call. Refused when the goal's shared limits
/// would be exceeded by consumed plus outstanding plus this hold.
pub fn reserve(
    goal: &mut Goal,
    session: &str,
    tokens: u64,
    calls: u64,
    ttl_secs: u64,
) -> Result<String> {
    if session.trim().is_empty() {
        return Err(HarnessError::Usage(
            "a budget reservation requires a session".to_owned(),
        ));
    }
    if tokens == 0 && calls == 0 {
        return Err(HarnessError::Usage(
            "a budget reservation must hold tokens or calls".to_owned(),
        ));
    }
    release_expired(goal, &now_rfc3339());
    let max = goal.budget.max_concurrent_reservations;
    if max > 0 && goal.usage.reservations.len() >= max as usize {
        return Err(HarnessError::Budget(format!(
            "{} already holds {} concurrent reservations (max {max})",
            goal.id,
            goal.usage.reservations.len()
        )));
    }
    if let Some(limit) = goal.budget.token_limit {
        let committed = goal.usage.committed_tokens();
        if committed.saturating_add(tokens) > limit {
            return Err(HarnessError::Budget(format!(
                "{} would exceed its token limit: {committed} committed + {tokens} > {limit}",
                goal.id
            )));
        }
    }
    if let Some(limit) = goal.budget.model_call_limit {
        let committed = goal.usage.committed_calls();
        if committed.saturating_add(calls) > limit {
            return Err(HarnessError::Budget(format!(
                "{} would exceed its model-call limit: {committed} committed + {calls} > {limit}",
                goal.id
            )));
        }
    }
    let id = goal.usage.next_id("RSV", &goal.id, &compact_now());
    goal.usage.reservations.push(BudgetReservation {
        id: id.clone(),
        session: session.to_owned(),
        tokens,
        calls,
        created_at: now_rfc3339(),
        expires_at: plus_seconds(ttl_secs),
    });
    Ok(id)
}

/// Settle a reservation exactly once. A repeated settlement returns the
/// original entry without charging again.
pub fn settle(goal: &mut Goal, settlement: &Settlement<'_>) -> Result<UsageEntry> {
    if let Some(existing) = goal.usage.entry_for_reservation(settlement.reservation) {
        return Ok(existing.clone());
    }
    let position = goal
        .usage
        .reservations
        .iter()
        .position(|reservation| reservation.id == settlement.reservation)
        .ok_or_else(|| {
            HarnessError::Budget(format!(
                "unknown or already expired reservation {}",
                settlement.reservation
            ))
        })?;
    let reservation = goal.usage.reservations[position].clone();
    if reservation.session != settlement.session {
        return Err(HarnessError::Refused(format!(
            "reservation {} belongs to another session",
            reservation.id
        )));
    }
    let billed = reservation.tokens.saturating_add(0);
    let measured = settlement
        .input_tokens
        .saturating_sub(settlement.cached_input_tokens)
        .saturating_add(settlement.output_tokens);
    let charged_tokens = match settlement.basis {
        UsageBasis::Measured | UsageBasis::Estimated => measured,
        UsageBasis::Unknown => {
            if reservation.tokens == 0 {
                return Err(HarnessError::Budget(
                    "unknown usage needs a non-zero token hold; it cannot be charged as zero"
                        .to_owned(),
                ));
            }
            billed
        }
    };
    let calls = settlement.model_calls.max(reservation.calls).max(1);
    let id = goal.usage.next_id("USE", &goal.id, &compact_now());
    let entry = UsageEntry {
        id,
        session: settlement.session.to_owned(),
        reservation: Some(reservation.id),
        basis: settlement.basis,
        input_tokens: settlement.input_tokens,
        cached_input_tokens: settlement.cached_input_tokens,
        output_tokens: settlement.output_tokens,
        charged_tokens,
        model_calls: calls,
        attempts: settlement.attempts,
        duration_ms: settlement.duration_ms,
        at: now_rfc3339(),
        note: settlement.note.map(str::to_owned),
    };
    goal.usage.reservations.remove(position);
    goal.usage.consumed_tokens = goal.usage.consumed_tokens.saturating_add(charged_tokens);
    goal.usage.consumed_calls = goal.usage.consumed_calls.saturating_add(calls);
    match settlement.basis {
        UsageBasis::Measured => {
            goal.usage.measured_tokens = goal.usage.measured_tokens.saturating_add(charged_tokens);
        }
        UsageBasis::Estimated => {
            goal.usage.estimated_tokens =
                goal.usage.estimated_tokens.saturating_add(charged_tokens);
            goal.usage.measured_tokens = goal.usage.measured_tokens.saturating_add(measured);
        }
        UsageBasis::Unknown => {
            goal.usage.unknown_calls = goal.usage.unknown_calls.saturating_add(calls);
        }
    }
    goal.usage.attempts = goal.usage.attempts.saturating_add(settlement.attempts);
    goal.usage.duration_ms = goal
        .usage
        .duration_ms
        .saturating_add(settlement.duration_ms);
    goal.usage.entries.push(entry.clone());
    goal.updated_at = now_rfc3339();
    Ok(entry)
}

/// Explicitly increase goal limits. Only this increments the budget revision,
/// which is what allows a budget-limited goal to resume.
pub fn increase(
    goal: &mut Goal,
    actor: &str,
    tokens: u64,
    calls: u64,
    attempts: u64,
    seconds: u64,
) -> Result<()> {
    if actor.trim().is_empty() {
        return Err(HarnessError::Usage(
            "increasing a goal budget requires an authorizing actor".to_owned(),
        ));
    }
    if tokens == 0 && calls == 0 && attempts == 0 && seconds == 0 {
        return Err(HarnessError::Usage(
            "budget increase must raise at least one limit".to_owned(),
        ));
    }
    if tokens > 0 {
        goal.budget.token_limit = Some(goal.budget.token_limit.unwrap_or(0).saturating_add(tokens));
    }
    if calls > 0 {
        goal.budget.model_call_limit = Some(
            goal.budget
                .model_call_limit
                .unwrap_or(0)
                .saturating_add(calls),
        );
    }
    if attempts > 0 {
        goal.budget.attempt_limit = Some(
            goal.budget
                .attempt_limit
                .unwrap_or(0)
                .saturating_add(attempts),
        );
    }
    if seconds > 0 {
        goal.budget.duration_limit_secs = Some(
            goal.budget
                .duration_limit_secs
                .unwrap_or(0)
                .saturating_add(seconds),
        );
    }
    goal.budget.revision = goal.budget.revision.saturating_add(1);
    goal.updated_at = now_rfc3339();
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::*;
    use crate::model::{GoalBudget, GoalProgress, GoalStatus, GoalUsage};

    fn goal(limit: Option<u64>) -> Goal {
        Goal {
            id: "G-1".to_owned(),
            title: "T".to_owned(),
            objective: "O".to_owned(),
            acceptance: Vec::new(),
            requirements: Vec::new(),
            scope: Default::default(),
            revision: 0,
            status: GoalStatus::Active,
            status_reason: None,
            authorized_by: Some("user".to_owned()),
            created_by: "S-1".to_owned(),
            created_at: String::new(),
            updated_at: String::new(),
            budget: GoalBudget {
                token_limit: limit,
                ..GoalBudget::default()
            },
            usage: GoalUsage::default(),
            progress: GoalProgress::default(),
            blockers: Vec::new(),
            waits: Vec::new(),
            checkpoints: Vec::new(),
            participants: Default::default(),
            lease: None,

            lease_epoch: 0,
            budget_limited_revision: None,
            completion: None,

            prompts: Vec::new(),

            executions: Vec::new(),
        }
    }

    fn settlement<'a>(reservation: &'a str, basis: UsageBasis) -> Settlement<'a> {
        Settlement {
            reservation,
            session: "S-1",
            basis,
            input_tokens: 100,
            cached_input_tokens: 40,
            output_tokens: 30,
            model_calls: 1,
            attempts: 1,
            duration_ms: 5,
            note: None,
        }
    }

    #[test]
    fn reservations_cannot_overspend_the_shared_limit() {
        let mut goal = goal(Some(100));
        reserve(&mut goal, "S-1", 60, 1, 60).expect("first hold");
        assert!(reserve(&mut goal, "S-2", 60, 1, 60).is_err());
        reserve(&mut goal, "S-2", 40, 1, 60).expect("exact remainder");
        assert!(reserve(&mut goal, "S-3", 1, 1, 60).is_err());
    }

    #[test]
    fn settlement_is_idempotent() {
        let mut goal = goal(Some(100));
        let id = reserve(&mut goal, "S-1", 50, 1, 60).expect("hold");
        let first = settle(&mut goal, &settlement(&id, UsageBasis::Measured)).expect("settle");
        let second = settle(&mut goal, &settlement(&id, UsageBasis::Measured)).expect("replay");
        assert_eq!(first, second);
        assert_eq!(goal.usage.consumed_tokens, 90);
        assert_eq!(goal.usage.consumed_calls, 1);
    }

    #[test]
    fn unknown_usage_is_never_zero() {
        let mut goal = goal(Some(100));
        let id = reserve(&mut goal, "S-1", 25, 2, 60).expect("hold");
        let entry = settle(&mut goal, &settlement(&id, UsageBasis::Unknown)).expect("settle");
        assert_eq!(entry.charged_tokens, 25);
        assert_eq!(goal.usage.unknown_calls, 2);
        assert_eq!(goal.usage.consumed_tokens, 25);
    }

    #[test]
    fn unknown_settlement_requires_a_token_hold() {
        let mut goal = goal(None);
        let id = reserve(&mut goal, "S-1", 0, 1, 60).expect("call-only hold");
        assert!(settle(&mut goal, &settlement(&id, UsageBasis::Unknown)).is_err());
    }

    #[test]
    fn expired_holds_release_capacity() {
        let mut goal = goal(Some(10));
        goal.usage.reservations.push(BudgetReservation {
            id: "R-old".to_owned(),
            session: "S-9".to_owned(),
            tokens: 10,
            calls: 1,
            created_at: "2000-01-01T00:00:00Z".to_owned(),
            expires_at: "2000-01-01T00:01:00Z".to_owned(),
        });
        // Reserve reclaims expired holds inside the same transaction instead
        // of failing on capacity that is no longer committed.
        reserve(&mut goal, "S-1", 5, 1, 60).expect("expired capacity is reclaimed");
        assert_eq!(goal.usage.reservations.len(), 1);
        assert_eq!(goal.usage.outstanding_tokens(), 5);
    }
}
