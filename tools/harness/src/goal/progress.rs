//! Meaningful-progress detection and bounded circuit breakers.
//!
//! Progress is derived only from authoritative state: task lifecycle and
//! verification status, fresh evidence identities and fingerprints,
//! requirement registry hashes, blockers, waits, acceptance criteria, and
//! budget revisions. Tool calls, output length, file counts, elapsed time, and
//! model assertions never count as progress.

use crate::model::{EvidenceRecord, Goal, GoalConfig};
use crate::store::{EngineSnapshot, now_rfc3339, sha256_hex};

/// What one evaluated round produced.
#[derive(Clone, Copy, Debug)]
pub enum RoundOutcome<'a> {
    /// A task was selected for execution.
    Continued,
    /// A durable wait or gating condition stopped execution.
    Waited,
    /// Execution failed with this classified error.
    Failed(&'a str),
    /// Completion evidence was confirmed.
    Verified,
}

/// Classification of a round against the previous authoritative state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgressClass {
    Meaningful,
    Waited,
    NoProgress,
}

/// Why the circuit breaker opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BreakerReason {
    Stagnant,
    RepeatedFailure,
}

impl BreakerReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stagnant => "stagnant",
            Self::RepeatedFailure => "repeated_failure",
        }
    }
}

/// Hash the authoritative inputs a goal's next action depends on.
pub fn fingerprint(snapshot: &EngineSnapshot, goal: &Goal, evidence: &[EvidenceRecord]) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut requirements = goal.requirements.clone();
    requirements.sort();
    for requirement in &requirements {
        lines.push(format!("req:{requirement}"));
        if let Some(hash) = snapshot.state.registry_entries.get(requirement) {
            lines.push(format!("registry:{requirement}:{hash}"));
        }
        for task in snapshot
            .tasks
            .tasks
            .iter()
            .filter(|task| task.requirement == *requirement)
        {
            lines.push(format!(
                "task:{}:{}:{}:{}",
                task.id,
                task.status.as_str(),
                task.verification_status.as_str(),
                task.last_failure
                    .as_ref()
                    .map(|failure| format!("{:?}@{}", failure.kind, failure.at))
                    .unwrap_or_default()
            ));
        }
        for blocker in snapshot.blockers.open().filter(|blocker| {
            blocker.task.as_deref().is_some_and(|task| {
                snapshot
                    .tasks
                    .by_id(task)
                    .is_some_and(|task| task.requirement == *requirement)
            })
        }) {
            lines.push(format!("blocker:{}", blocker.id));
        }
    }
    for blocker in goal.open_blockers() {
        lines.push(format!("goal-blocker:{}", blocker.id));
    }
    for wait in goal.open_waits() {
        lines.push(format!("wait:{}:{}", wait.kind.as_str(), wait.target));
    }
    for criterion in &goal.acceptance {
        lines.push(format!(
            "criterion:{}:{}",
            criterion.id,
            criterion.satisfied_at.is_some()
        ));
    }
    for record in evidence
        .iter()
        .filter(|record| requirements.contains(&record.requirement))
    {
        lines.push(format!(
            "evidence:{}:{}:{:?}:{}",
            record.id, record.gate, record.status, record.fingerprint.digest
        ));
    }
    lines.push(format!("revision:{}", goal.revision));
    lines.push(format!("budget-revision:{}", goal.budget.revision));
    lines.sort();
    sha256_hex(lines.join("\n").as_bytes())
}

/// Record a round and classify it. `fingerprint` must be computed *before*
/// the round changes state so an unchanged fingerprint means no progress.
pub fn record(goal: &mut Goal, fingerprint: &str, outcome: RoundOutcome<'_>) -> ProgressClass {
    let previous = goal.progress.fingerprint.clone();
    let changed = previous != fingerprint;
    let class = match outcome {
        RoundOutcome::Waited => ProgressClass::Waited,
        RoundOutcome::Verified => {
            goal.progress.no_progress_rounds = 0;
            goal.progress.consecutive_failures = 0;
            goal.progress.last_error = None;
            goal.progress.last_progress_at = now_rfc3339();
            ProgressClass::Meaningful
        }
        RoundOutcome::Continued => {
            if changed {
                goal.progress.no_progress_rounds = 0;
                goal.progress.last_progress_at = now_rfc3339();
                ProgressClass::Meaningful
            } else {
                goal.progress.no_progress_rounds =
                    goal.progress.no_progress_rounds.saturating_add(1);
                ProgressClass::NoProgress
            }
        }
        RoundOutcome::Failed(error) => {
            goal.progress.consecutive_failures =
                goal.progress.consecutive_failures.saturating_add(1);
            if goal.progress.last_error.as_deref() == Some(error) || !changed {
                goal.progress.no_progress_rounds =
                    goal.progress.no_progress_rounds.saturating_add(1);
            } else {
                goal.progress.no_progress_rounds = 0;
            }
            goal.progress.last_error = Some(error.to_owned());
            ProgressClass::NoProgress
        }
    };
    goal.progress.fingerprint = fingerprint.to_owned();
    goal.progress.last_round = Some(crate::model::GoalRound {
        at: now_rfc3339(),
        fingerprint: fingerprint.to_owned(),
        outcome: match class {
            ProgressClass::Meaningful => "continue",
            ProgressClass::Waited => "wait",
            ProgressClass::NoProgress => "no_progress",
        }
        .to_owned(),
        task: None,
        reason: None,
    });
    class
}

/// Evaluate the bounded circuit breaker. Opening it pauses continuation; it
/// never declares the goal complete.
pub fn breaker(goal: &Goal, config: &GoalConfig) -> Option<BreakerReason> {
    if goal.progress.no_progress_rounds >= config.max_stagnant_rounds {
        return Some(BreakerReason::Stagnant);
    }
    if goal.progress.consecutive_failures >= config.max_consecutive_failures {
        return Some(BreakerReason::RepeatedFailure);
    }
    None
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::*;
    use crate::model::{BlockersFile, StateFile};
    use crate::model::{GoalBudget, GoalProgress, GoalStatus, GoalUsage, TasksFile};

    fn snapshot() -> EngineSnapshot {
        EngineSnapshot {
            tasks: TasksFile {
                schema: 1,
                revision: 0,
                tasks: Vec::new(),
            },
            state: crate::model::StateDocument {
                core: StateFile {
                    schema: 1,
                    revision: 0,
                    registry_hash: String::new(),
                    registry_ids: Vec::new(),
                    registry_entries: Default::default(),
                    session: None,
                    sessions: Default::default(),
                    active_task: None,
                    active_tasks: Default::default(),
                    tasks_completed_this_session: 0,
                    completed_by_session: Default::default(),
                    last_command: None,
                    updated_at: String::new(),
                },
                collaboration: Default::default(),
                goals: Default::default(),
            },
            blockers: BlockersFile {
                schema: 1,
                revision: 0,
                blockers: Vec::new(),
            },
        }
    }

    fn goal() -> Goal {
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
    fn unchanged_state_is_not_progress() {
        let mut goal = goal();
        let digest = fingerprint(&snapshot(), &goal, &[]);
        assert_eq!(
            record(&mut goal, &digest, RoundOutcome::Continued),
            ProgressClass::Meaningful
        );
        assert_eq!(
            record(&mut goal, &digest, RoundOutcome::Continued),
            ProgressClass::NoProgress
        );
        assert_eq!(goal.progress.no_progress_rounds, 1);
    }

    #[test]
    fn waiting_does_not_open_the_breaker() {
        let mut goal = goal();
        let config = GoalConfig::default();
        let digest = fingerprint(&snapshot(), &goal, &[]);
        for _ in 0..10 {
            record(&mut goal, &digest, RoundOutcome::Waited);
        }
        assert_eq!(goal.progress.no_progress_rounds, 0);
        assert_eq!(breaker(&goal, &config), None);
    }

    #[test]
    fn repeated_failures_open_the_breaker() {
        let mut goal = goal();
        let config = GoalConfig::default();
        let digest = fingerprint(&snapshot(), &goal, &[]);
        for _ in 0..3 {
            record(&mut goal, &digest, RoundOutcome::Failed("same"));
        }
        assert_eq!(
            breaker(&goal, &config),
            Some(BreakerReason::RepeatedFailure)
        );
    }
}
