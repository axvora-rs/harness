//! Durable goal model: objective, acceptance criteria, lifecycle, budgets.
//!
//! A goal is an objective with an explicit, evidence-checked definition of
//! done. It never replaces the task graph, evidence store, session leases, or
//! collaboration state; it references them. The lifecycle adds the states
//! Codex's goal runtime distinguishes (active, paused, blocked,
//! budget-limited, complete) plus waiting, stalled, verifying, and cancelled,
//! which the documented polling/stagnation failure modes require.

use serde::{Deserialize, Serialize};

use super::{
    CompletionClaim, GoalBlocker, GoalBudget, GoalCheckpoint, GoalExecution, GoalLease,
    GoalParticipant, GoalProgress, GoalPromptRecord, GoalRole, GoalUsage, WaitCondition,
};

/// Typed goal lifecycle states.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum GoalStatus {
    #[default]
    Draft,
    Active,
    Waiting,
    Blocked,
    Paused,
    Stalled,
    BudgetLimited,
    Verifying,
    Completed,
    Cancelled,
}

impl GoalStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Active => "active",
            Self::Waiting => "waiting",
            Self::Blocked => "blocked",
            Self::Paused => "paused",
            Self::Stalled => "stalled",
            Self::BudgetLimited => "budget_limited",
            Self::Verifying => "verifying",
            Self::Completed => "completed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "draft" => Self::Draft,
            "active" => Self::Active,
            "waiting" => Self::Waiting,
            "blocked" => Self::Blocked,
            "paused" => Self::Paused,
            "stalled" => Self::Stalled,
            "budget_limited" | "budget-limited" => Self::BudgetLimited,
            "verifying" => Self::Verifying,
            "completed" | "complete" => Self::Completed,
            "cancelled" | "canceled" => Self::Cancelled,
            _ => return None,
        })
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Cancelled)
    }

    /// Enforced transition graph. Anything not listed is refused.
    ///
    /// `Completed` may return to `Verifying` only for evidence invalidation,
    /// and `BudgetLimited` may return to `Active` only after an explicit
    /// budget revision (both checked by the lifecycle guards).
    pub fn can_transition_to(self, next: Self) -> bool {
        use GoalStatus::*;
        matches!(
            (self, next),
            (Draft, Active)
                | (Draft, Cancelled)
                | (Active, Waiting)
                | (Active, Blocked)
                | (Active, Paused)
                | (Active, Stalled)
                | (Active, BudgetLimited)
                | (Active, Verifying)
                | (Active, Completed)
                | (Active, Cancelled)
                | (Waiting, Active)
                | (Waiting, Blocked)
                | (Waiting, Paused)
                | (Waiting, Stalled)
                | (Waiting, BudgetLimited)
                | (Waiting, Cancelled)
                | (Blocked, Active)
                | (Blocked, Waiting)
                | (Blocked, Paused)
                | (Blocked, Cancelled)
                | (Paused, Active)
                | (Paused, Cancelled)
                | (Stalled, Active)
                | (Stalled, Blocked)
                | (Stalled, Paused)
                | (Stalled, Cancelled)
                | (BudgetLimited, Active)
                | (BudgetLimited, Paused)
                | (BudgetLimited, Cancelled)
                | (Verifying, Active)
                | (Verifying, Completed)
                | (Verifying, Blocked)
                | (Verifying, Stalled)
                | (Verifying, BudgetLimited)
                | (Verifying, Paused)
                | (Verifying, Cancelled)
                | (Completed, Verifying)
        )
    }
}

/// One verifiable condition for declaring the goal done.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct AcceptanceCriterion {
    pub id: String,
    pub statement: String,
    /// Harness requirement whose task and fresh evidence must prove this.
    #[serde(default)]
    pub requirement: Option<String>,
    /// Quality gate id that must have fresh passing evidence.
    #[serde(default)]
    pub gate: Option<String>,
    /// Evidence record a human cites for a manual criterion. Still verified.
    #[serde(default)]
    pub satisfied_by: Option<String>,
    #[serde(default)]
    pub satisfied_at: Option<String>,
}

impl AcceptanceCriterion {
    /// A criterion is machine-checkable only when it names harness evidence.
    pub fn is_verifiable(&self) -> bool {
        self.requirement.is_some() || self.gate.is_some()
    }
}

/// Repository and requirement scope of a goal.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct GoalScope {
    /// AXVORA repositories this goal may touch.
    #[serde(default)]
    pub repositories: Vec<String>,
    /// Implementation paths this goal may change.
    #[serde(default)]
    pub paths: Vec<String>,
}

/// A durable objective with explicit acceptance criteria.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Goal {
    pub id: String,
    pub title: String,
    pub objective: String,
    #[serde(default)]
    pub acceptance: Vec<AcceptanceCriterion>,
    /// Requirement ids this goal is responsible for.
    #[serde(default)]
    pub requirements: Vec<String>,
    #[serde(default)]
    pub scope: GoalScope,
    /// Incremented on every authorized objective or acceptance change.
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub status: GoalStatus,
    #[serde(default)]
    pub status_reason: Option<String>,
    /// Set only by an explicit user-authorized activation.
    #[serde(default)]
    pub authorized_by: Option<String>,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub budget: GoalBudget,
    #[serde(default)]
    pub usage: GoalUsage,
    #[serde(default)]
    pub progress: GoalProgress,
    #[serde(default)]
    pub blockers: Vec<GoalBlocker>,
    #[serde(default)]
    pub waits: Vec<WaitCondition>,
    #[serde(default)]
    pub checkpoints: Vec<GoalCheckpoint>,
    /// Sessions contributing to this goal, keyed by session id.
    #[serde(default)]
    pub participants: std::collections::BTreeMap<String, GoalParticipant>,
    #[serde(default)]
    pub lease: Option<GoalLease>,
    /// Monotonic lease fencing source; never decreases, even when the lease
    /// is cleared by a pause.
    #[serde(default)]
    pub lease_epoch: u64,
    /// Budget revision at which the goal entered `budget_limited`.
    #[serde(default)]
    pub budget_limited_revision: Option<u64>,
    #[serde(default)]
    pub completion: Option<CompletionClaim>,
    /// Bounded continuation-prompt provenance, newest last.
    #[serde(default)]
    pub prompts: Vec<GoalPromptRecord>,
    /// Bounded execution-attempt ledger, newest last.
    #[serde(default)]
    pub executions: Vec<GoalExecution>,
}

impl Goal {
    pub fn open_blockers(&self) -> impl Iterator<Item = &GoalBlocker> {
        self.blockers.iter().filter(|blocker| blocker.is_open())
    }

    pub fn open_waits(&self) -> impl Iterator<Item = &WaitCondition> {
        self.waits.iter().filter(|wait| wait.is_open())
    }

    pub fn acceptance_criterion(&self, id: &str) -> Option<&AcceptanceCriterion> {
        self.acceptance.iter().find(|criterion| criterion.id == id)
    }

    pub fn participant(&mut self, session: &str, now: &str) -> &mut GoalParticipant {
        self.participants
            .entry(session.to_owned())
            .or_insert_with(|| GoalParticipant {
                session: session.to_owned(),
                agent: None,
                role: GoalRole::Contributor,
                joined_at: now.to_owned(),
                last_seen: now.to_owned(),
            })
    }

    /// Remaining tokens under the token limit, if one is configured.
    /// Outstanding reservations reduce the remainder.
    pub fn remaining_tokens(&self) -> Option<u64> {
        self.budget
            .token_limit
            .map(|limit| limit.saturating_sub(self.usage.committed_tokens()))
    }

    /// True when a configured limit is exhausted (consumed + reserved).
    pub fn is_budget_exhausted(&self) -> bool {
        let tokens = self
            .budget
            .token_limit
            .is_some_and(|limit| self.usage.committed_tokens() >= limit);
        let calls = self
            .budget
            .model_call_limit
            .is_some_and(|limit| self.usage.committed_calls() >= limit);
        tokens || calls
    }
}
