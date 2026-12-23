//! Goal use cases over the harness snapshot: create, inspect, authorize,
//! revise, block, lease, wait, wake, and checkpoint.
//!
//! Every mutation goes through `Harness::mutate`, so goals, tasks, blockers,
//! and collaboration state commit in one journaled transaction.

use crate::error::{HarnessError, Result};
use crate::model::{AcceptanceCriterion, Goal, GoalRole, GoalStatus};
use crate::store::{EngineSnapshot, Harness, compact_now, now_rfc3339};

/// Longest accepted objective, matching Codex's goal objective bound.
pub const MAX_OBJECTIVE_CHARS: usize = 4_000;

/// One acceptance criterion supplied at creation or revision time.
#[derive(Clone, Debug)]
pub struct AcceptanceSpec {
    pub statement: String,
    pub requirement: Option<String>,
    pub gate: Option<String>,
}

/// Inputs for a new goal.
#[derive(Clone, Debug)]
pub struct CreateRequest {
    pub title: String,
    pub objective: String,
    pub requirements: Vec<String>,
    pub acceptance: Vec<AcceptanceSpec>,
    pub repositories: Vec<String>,
    pub paths: Vec<String>,
    pub token_limit: Option<u64>,
    pub model_call_limit: Option<u64>,
    pub attempt_limit: Option<u64>,
    pub duration_limit_secs: Option<u64>,
}

pub(super) fn goal_mut<'a>(snapshot: &'a mut EngineSnapshot, id: &str) -> Result<&'a mut Goal> {
    snapshot
        .state
        .goals
        .by_id_mut(id)
        .ok_or_else(|| HarnessError::Usage(format!("unknown goal {id}")))
}

pub(super) fn goal_ref<'a>(snapshot: &'a EngineSnapshot, id: &str) -> Result<&'a Goal> {
    snapshot
        .state
        .goals
        .by_id(id)
        .ok_or_else(|| HarnessError::Usage(format!("unknown goal {id}")))
}

pub(super) fn touch(goal: &mut Goal) {
    goal.updated_at = now_rfc3339();
}

/// Create a draft goal. It starts no execution until explicitly activated.
pub fn create(h: &Harness, request: CreateRequest) -> Result<Goal> {
    let objective = request.objective.trim();
    if objective.is_empty() {
        return Err(HarnessError::Usage("goal objective is empty".to_owned()));
    }
    if objective.chars().count() > MAX_OBJECTIVE_CHARS {
        return Err(HarnessError::Usage(format!(
            "goal objective exceeds {MAX_OBJECTIVE_CHARS} characters"
        )));
    }
    if request.requirements.is_empty() && request.acceptance.is_empty() {
        return Err(HarnessError::Usage(
            "a goal needs a requirement or an acceptance criterion to be verifiable".to_owned(),
        ));
    }
    let registry = h.requirements()?;
    for requirement in &request.requirements {
        if registry.by_id(requirement).is_none() {
            return Err(HarnessError::Config(format!(
                "unknown requirement {requirement}"
            )));
        }
    }
    let session = h.ensure_session(None)?;
    h.mutate_full(|snapshot| {
        let stamp = compact_now();
        let id = snapshot.state.goals.next_id(&stamp);
        let now = now_rfc3339();
        let mut acceptance: Vec<AcceptanceCriterion> = request
            .acceptance
            .iter()
            .enumerate()
            .map(|(index, spec)| AcceptanceCriterion {
                id: format!("AC-{}", index + 1),
                statement: spec.statement.clone(),
                requirement: spec.requirement.clone(),
                gate: spec.gate.clone(),
                satisfied_by: None,
                satisfied_at: None,
            })
            .collect();
        if acceptance.is_empty() {
            for (index, requirement) in request.requirements.iter().enumerate() {
                acceptance.push(AcceptanceCriterion {
                    id: format!("AC-{}", index + 1),
                    statement: format!("{requirement} is verified with fresh evidence"),
                    requirement: Some(requirement.clone()),
                    gate: None,
                    satisfied_by: None,
                    satisfied_at: None,
                });
            }
        }
        let mut goal = Goal {
            id: id.clone(),
            title: request.title.trim().to_owned(),
            objective: objective.to_owned(),
            acceptance,
            requirements: request.requirements.clone(),
            scope: crate::model::GoalScope {
                repositories: request.repositories.clone(),
                paths: request.paths.clone(),
            },
            revision: 0,
            status: GoalStatus::Draft,
            status_reason: None,
            authorized_by: None,
            created_by: session.clone(),
            created_at: now.clone(),
            updated_at: now.clone(),
            budget: crate::model::GoalBudget {
                token_limit: request.token_limit,
                model_call_limit: request.model_call_limit,
                attempt_limit: request.attempt_limit,
                duration_limit_secs: request.duration_limit_secs,
                ..Default::default()
            },
            usage: Default::default(),
            progress: Default::default(),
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
        };
        let participant = goal.participant(&session, &now);
        participant.role = GoalRole::Owner;
        snapshot.state.goals.goals.push(goal.clone());
        snapshot.state.goals.updated_at = now;
        Ok(goal)
    })
}

/// Goals, newest first. Terminal goals are hidden unless `all`.
pub fn list(h: &Harness, all: bool) -> Result<Vec<Goal>> {
    let snapshot = h.snapshot_full()?;
    let mut goals: Vec<Goal> = snapshot
        .state
        .goals
        .goals
        .into_iter()
        .filter(|goal| all || !goal.status.is_terminal())
        .collect();
    goals.reverse();
    Ok(goals)
}

/// Reopen a completed goal whose completion fingerprint is stale.
pub fn refresh(h: &Harness, id: &str) -> Result<bool> {
    let snapshot = h.snapshot_full()?;
    let goal = goal_ref(&snapshot, id)?.clone();
    if goal.status != GoalStatus::Completed {
        return Ok(false);
    }
    let records = crate::evidence::load_all(h)?;
    let current = super::progress::fingerprint(&snapshot, &goal, &records);
    if super::completion::claim_is_fresh(&goal, &current) {
        return Ok(false);
    }
    h.mutate_full(|snapshot| {
        let goal = goal_mut(snapshot, id)?;
        if goal.status != GoalStatus::Completed {
            return Ok(false);
        }
        super::lifecycle::transition(
            goal,
            GoalStatus::Verifying,
            "harness",
            Some("completion evidence is stale; re-verify"),
        )?;
        Ok(true)
    })
}

/// One goal after refreshing any stale completion claim.
pub fn show(h: &Harness, id: &str) -> Result<Goal> {
    refresh(h, id)?;
    let snapshot = h.snapshot_full()?;
    Ok(goal_ref(&snapshot, id)?.clone())
}

/// Explicitly authorize and activate a goal.
pub fn activate(h: &Harness, id: &str, actor: &str, reason: Option<&str>) -> Result<Goal> {
    let session = h.ensure_session(None)?;
    h.mutate_full(|snapshot| {
        let goal = goal_mut(snapshot, id)?;
        super::lifecycle::activate(goal, actor, reason)?;
        let now = now_rfc3339();
        goal.participant(&session, &now).last_seen = now.clone();
        Ok(goal.clone())
    })
}

/// Move a goal to `Paused`; continuation authority is released.
pub fn pause(h: &Harness, id: &str, actor: &str, reason: Option<&str>) -> Result<Goal> {
    transition(h, id, GoalStatus::Paused, actor, reason)
}

/// Resume an explicitly paused, stalled, blocked, waiting, or budget-raised
/// goal. Leaving `budget_limited` still requires a budget revision.
pub fn resume(h: &Harness, id: &str, actor: &str, reason: Option<&str>) -> Result<Goal> {
    transition(h, id, GoalStatus::Active, actor, reason)
}

/// Cancel a goal permanently.
pub fn cancel(h: &Harness, id: &str, actor: &str, reason: &str) -> Result<Goal> {
    if reason.trim().is_empty() {
        return Err(HarnessError::Usage(
            "cancelling a goal requires a reason".to_owned(),
        ));
    }
    transition(h, id, GoalStatus::Cancelled, actor, Some(reason))
}

fn transition(
    h: &Harness,
    id: &str,
    to: GoalStatus,
    actor: &str,
    reason: Option<&str>,
) -> Result<Goal> {
    h.mutate_full(|snapshot| {
        let goal = goal_mut(snapshot, id)?;
        super::lifecycle::transition(goal, to, actor, reason)?;
        Ok(goal.clone())
    })
}

/// Authorized objective or acceptance change. Invalidates completion.
#[derive(Clone, Debug, Default)]
pub struct Revision {
    pub actor: String,
    pub reason: Option<String>,
    pub title: Option<String>,
    pub objective: Option<String>,
    pub add_requirements: Vec<String>,
    pub remove_requirements: Vec<String>,
    pub add_acceptance: Vec<AcceptanceSpec>,
    pub remove_acceptance: Vec<String>,
}

pub fn revise(h: &Harness, id: &str, revision: Revision) -> Result<Goal> {
    if revision.actor.trim().is_empty() {
        return Err(HarnessError::Usage(
            "revising a goal requires an authorizing actor".to_owned(),
        ));
    }
    h.mutate_full(|snapshot| {
        let goal = goal_mut(snapshot, id)?;
        if let Some(objective) = &revision.objective {
            let objective = objective.trim();
            if objective.is_empty() || objective.chars().count() > MAX_OBJECTIVE_CHARS {
                return Err(HarnessError::Usage(
                    "goal objective must be non-empty and bounded".to_owned(),
                ));
            }
            goal.objective = objective.to_owned();
        }
        if let Some(title) = &revision.title {
            goal.title = title.trim().to_owned();
        }
        goal.requirements
            .retain(|requirement| !revision.remove_requirements.contains(requirement));
        for requirement in &revision.add_requirements {
            if !goal.requirements.contains(requirement) {
                goal.requirements.push(requirement.clone());
            }
        }
        goal.acceptance
            .retain(|criterion| !revision.remove_acceptance.contains(&criterion.id));
        for spec in &revision.add_acceptance {
            let next = goal.acceptance.len() + 1;
            goal.acceptance.push(AcceptanceCriterion {
                id: format!("AC-{next}"),
                statement: spec.statement.clone(),
                requirement: spec.requirement.clone(),
                gate: spec.gate.clone(),
                satisfied_by: None,
                satisfied_at: None,
            });
        }
        goal.revision = goal.revision.saturating_add(1);
        goal.completion = None;
        for criterion in &mut goal.acceptance {
            criterion.satisfied_at = None;
        }
        if goal.status == GoalStatus::Completed {
            super::lifecycle::transition(
                goal,
                GoalStatus::Verifying,
                &revision.actor,
                revision.reason.as_deref().or(Some("goal revised")),
            )?;
        }
        goal.status_reason = revision.reason.clone();
        touch(goal);
        Ok(goal.clone())
    })
}
