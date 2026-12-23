//! Goal execution budgets, reservations, and usage accounting.
//!
//! The billable-token formula (`input - cached_input + output`) and the rule
//! that usage of unknown size is never charged as zero are adapted from
//! Codex's Apache-2.0 `codex-rs/ext/goal/src/accounting.rs` (revision
//! `7012841`). The reservation ledger, idempotent settlement, and persistence
//! shape are AXVORA additions.

use serde::{Deserialize, Serialize};

fn default_max_concurrent_reservations() -> u32 {
    2
}

/// Hard limits for one goal.
///
/// `None` means unbounded: the harness records usage but never claims it can
/// enforce a limit the runtime did not provide.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct GoalBudget {
    #[serde(default)]
    pub token_limit: Option<u64>,
    #[serde(default)]
    pub model_call_limit: Option<u64>,
    #[serde(default)]
    pub attempt_limit: Option<u64>,
    #[serde(default)]
    pub duration_limit_secs: Option<u64>,
    /// Reservations one goal may hold at once across concurrent sessions.
    #[serde(default = "default_max_concurrent_reservations")]
    pub max_concurrent_reservations: u32,
    /// Incremented only by an explicit, authorized budget increase. A goal
    /// leaves `budget_limited` only when this revision has advanced.
    #[serde(default)]
    pub revision: u64,
}

impl Default for GoalBudget {
    fn default() -> Self {
        Self {
            token_limit: None,
            model_call_limit: None,
            attempt_limit: None,
            duration_limit_secs: None,
            max_concurrent_reservations: default_max_concurrent_reservations(),
            revision: 0,
        }
    }
}

/// How a usage figure was obtained. Unknown usage is recorded as unknown and
/// charged conservatively from its reservation; it is never treated as zero.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum UsageBasis {
    #[default]
    Measured,
    Estimated,
    Unknown,
}

impl UsageBasis {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Measured => "measured",
            Self::Estimated => "estimated",
            Self::Unknown => "unknown",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "measured" => Self::Measured,
            "estimated" => Self::Estimated,
            "unknown" => Self::Unknown,
            _ => return None,
        })
    }
}

/// One settled usage record. Entries are bounded; the totals below are not.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct UsageEntry {
    pub id: String,
    #[serde(default)]
    pub session: String,
    #[serde(default)]
    pub reservation: Option<String>,
    #[serde(default)]
    pub basis: UsageBasis,
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub cached_input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    /// Tokens actually charged against the goal budget.
    #[serde(default)]
    pub charged_tokens: u64,
    #[serde(default)]
    pub model_calls: u64,
    #[serde(default)]
    pub attempts: u64,
    #[serde(default)]
    pub duration_ms: u64,
    pub at: String,
    #[serde(default)]
    pub note: Option<String>,
}

impl UsageEntry {
    /// Tokens a measured call contributes: cached input is not billed twice.
    pub fn billable_tokens(&self) -> u64 {
        self.input_tokens
            .saturating_sub(self.cached_input_tokens)
            .saturating_add(self.output_tokens)
    }
}

/// A budget hold taken before a model call and settled afterwards.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct BudgetReservation {
    pub id: String,
    pub session: String,
    pub tokens: u64,
    pub calls: u64,
    pub created_at: String,
    pub expires_at: String,
}

impl BudgetReservation {
    pub fn is_expired(&self, now: &str) -> bool {
        self.expires_at.as_str() <= now
    }
}

/// Cumulative goal usage. Totals survive entry pruning, restarts, and goal
/// revisions.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct GoalUsage {
    #[serde(default)]
    pub entries: Vec<UsageEntry>,
    #[serde(default)]
    pub consumed_tokens: u64,
    #[serde(default)]
    pub consumed_calls: u64,
    #[serde(default)]
    pub measured_tokens: u64,
    #[serde(default)]
    pub estimated_tokens: u64,
    #[serde(default)]
    pub unknown_calls: u64,
    #[serde(default)]
    pub attempts: u64,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub reservations: Vec<BudgetReservation>,
    #[serde(default)]
    pub next_sequence: u64,
}

impl GoalUsage {
    pub fn outstanding_tokens(&self) -> u64 {
        self.reservations.iter().map(|entry| entry.tokens).sum()
    }

    pub fn outstanding_calls(&self) -> u64 {
        self.reservations.iter().map(|entry| entry.calls).sum()
    }

    /// Consumed plus currently reserved: what a new reservation must fit under.
    pub fn committed_tokens(&self) -> u64 {
        self.consumed_tokens
            .saturating_add(self.outstanding_tokens())
    }

    pub fn committed_calls(&self) -> u64 {
        self.consumed_calls.saturating_add(self.outstanding_calls())
    }

    /// Monotonic id shared by reservations and entries.
    pub fn next_id(&mut self, prefix: &str, goal: &str, stamp: &str) -> String {
        self.next_sequence = self.next_sequence.saturating_add(1);
        format!("{prefix}-{goal}-{stamp}-{}", self.next_sequence)
    }

    pub fn reservation(&self, id: &str) -> Option<&BudgetReservation> {
        self.reservations.iter().find(|entry| entry.id == id)
    }

    pub fn entry_for_reservation(&self, id: &str) -> Option<&UsageEntry> {
        self.entries
            .iter()
            .find(|entry| entry.reservation.as_deref() == Some(id))
    }

    /// Retain the newest `max` entries. Totals are unaffected.
    pub fn prune_entries(&mut self, max: usize) {
        if self.entries.len() > max {
            let excess = self.entries.len() - max;
            self.entries.drain(..excess);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_input_is_not_billed_twice() {
        let entry = UsageEntry {
            id: "U-1".to_owned(),
            session: String::new(),
            reservation: None,
            basis: UsageBasis::Measured,
            input_tokens: 1_000,
            cached_input_tokens: 600,
            output_tokens: 200,
            charged_tokens: 600,
            model_calls: 1,
            attempts: 1,
            duration_ms: 10,
            at: "2026-01-01T00:00:00Z".to_owned(),
            note: None,
        };
        assert_eq!(entry.billable_tokens(), 600);
    }

    #[test]
    fn committed_usage_includes_outstanding_reservations() {
        let mut usage = GoalUsage {
            consumed_tokens: 40,
            ..GoalUsage::default()
        };
        usage.reservations.push(BudgetReservation {
            id: "R-1".to_owned(),
            session: "S-1".to_owned(),
            tokens: 60,
            calls: 1,
            created_at: String::new(),
            expires_at: String::new(),
        });
        assert_eq!(usage.committed_tokens(), 100);
    }
}
