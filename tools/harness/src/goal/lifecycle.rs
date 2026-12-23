//! Typed goal lifecycle transitions and their explicit-authorization guards.
//!
//! The transition graph lives on [`GoalStatus`]; this module enforces the
//! guards the graph alone cannot express: activation requires recorded user
//! authorization, leaving `budget_limited` requires an authorized budget
//! revision, and completion requires a deterministic completion claim.

use crate::error::{HarnessError, Result};
use crate::model::{Goal, GoalStatus};
use crate::store::now_rfc3339;

/// Apply one lifecycle transition.
///
/// Every transition names an actor. Activations additionally require
/// `authorized_by` to be recorded, so a goal can never start itself.
pub fn transition(
    goal: &mut Goal,
    to: GoalStatus,
    actor: &str,
    reason: Option<&str>,
) -> Result<()> {
    let actor = actor.trim();
    if actor.is_empty() {
        return Err(HarnessError::Usage(
            "a goal transition requires a non-empty actor".to_owned(),
        ));
    }
    if goal.status == to {
        return Err(HarnessError::Refused(format!(
            "{} is already {}",
            goal.id,
            to.as_str()
        )));
    }
    if !goal.status.can_transition_to(to) {
        return Err(HarnessError::Refused(format!(
            "{} cannot transition from {} to {}",
            goal.id,
            goal.status.as_str(),
            to.as_str()
        )));
    }
    match to {
        GoalStatus::Active => {
            if goal.authorized_by.is_none() {
                return Err(HarnessError::Refused(format!(
                    "{} has no recorded user authorization; run `goal activate --actor <user>`",
                    goal.id
                )));
            }
            if goal.status == GoalStatus::BudgetLimited {
                let required = goal.budget_limited_revision.unwrap_or(0);
                if goal.budget.revision <= required {
                    return Err(HarnessError::Budget(format!(
                        "{} left budget-limited without a budget increase (revision {} <= {})",
                        goal.id, goal.budget.revision, required
                    )));
                }
            }
        }
        GoalStatus::Completed if goal.completion.is_none() => {
            return Err(HarnessError::Refused(format!(
                "{} cannot complete without a verified completion claim",
                goal.id
            )));
        }
        GoalStatus::Completed => {}
        _ => {}
    }

    let previous = goal.status;
    goal.status = to;
    goal.status_reason = reason.map(str::to_owned);
    if to == GoalStatus::BudgetLimited {
        goal.budget_limited_revision = Some(goal.budget.revision);
    }
    if to != GoalStatus::Active {
        // Continuation authority belongs to active execution only.
        goal.lease = None;
    }
    if to == GoalStatus::Verifying && previous == GoalStatus::Completed {
        // Reopening invalidates the old claim; it must be re-proven.
        goal.completion = None;
    }
    goal.updated_at = now_rfc3339();
    Ok(())
}

/// Record explicit user authorization and activate a draft goal.
pub fn activate(goal: &mut Goal, actor: &str, reason: Option<&str>) -> Result<()> {
    let actor = actor.trim();
    if actor.is_empty() {
        return Err(HarnessError::Usage(
            "activation requires the authorizing actor".to_owned(),
        ));
    }
    if goal.status == GoalStatus::Draft {
        goal.authorized_by = Some(actor.to_owned());
        goal.updated_at = now_rfc3339();
    }
    transition(goal, GoalStatus::Active, actor, reason)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::*;
    use crate::model::{GoalBudget, GoalProgress, GoalUsage};

    fn goal() -> Goal {
        Goal {
            id: "G-1".to_owned(),
            title: "T".to_owned(),
            objective: "O".to_owned(),
            acceptance: Vec::new(),
            requirements: Vec::new(),
            scope: Default::default(),
            revision: 0,
            status: GoalStatus::Draft,
            status_reason: None,
            authorized_by: None,
            created_by: "S-1".to_owned(),
            created_at: String::new(),
            updated_at: String::new(),
            budget: GoalBudget::default(),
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

    #[test]
    fn illegal_transitions_are_rejected() {
        assert!(!GoalStatus::Draft.can_transition_to(GoalStatus::Completed));
        assert!(!GoalStatus::Cancelled.can_transition_to(GoalStatus::Active));
        assert!(!GoalStatus::Active.can_transition_to(GoalStatus::Draft));
        assert!(GoalStatus::Active.can_transition_to(GoalStatus::Stalled));
        assert!(GoalStatus::Completed.can_transition_to(GoalStatus::Verifying));
    }

    #[test]
    fn activation_requires_recorded_authorization() {
        let mut goal = goal();
        let refused = transition(&mut goal, GoalStatus::Active, "agent", None);
        assert!(refused.is_err());
        activate(&mut goal, "user", Some("approved")).expect("authorized activation");
        assert_eq!(goal.status, GoalStatus::Active);
        assert_eq!(goal.authorized_by.as_deref(), Some("user"));
    }

    #[test]
    fn leaving_budget_limited_requires_a_budget_revision() {
        let mut goal = goal();
        activate(&mut goal, "user", None).expect("activate");
        transition(&mut goal, GoalStatus::BudgetLimited, "system", None).expect("limit");
        assert!(transition(&mut goal, GoalStatus::Active, "user", None).is_err());
        goal.budget.revision = 1;
        transition(&mut goal, GoalStatus::Active, "user", None).expect("raised budget");
    }

    #[test]
    fn completion_requires_a_claim() {
        let mut goal = goal();
        activate(&mut goal, "user", None).expect("activate");
        transition(&mut goal, GoalStatus::Verifying, "user", None).expect("verify");
        assert!(transition(&mut goal, GoalStatus::Completed, "user", None).is_err());
    }
}
