//! Event-driven continuation decisions.
//!
//! Idle is not actionable work. A continuation happens only when the goal is
//! active and authorized, a valid execution lease is held by this session, no
//! higher-priority interaction is pending, policy and budget checks pass, and
//! a dependency-satisfied task is ready. Otherwise the decision names the
//! durable condition to wait for. This function never calls a model, so
//! waiting on unchanged state spends no tokens.

use crate::model::{ContinuationAuthority, Goal, GoalConfig, GoalStatus, Task, TaskStatus};
use crate::store::{EngineSnapshot, parse_timestamp};

/// A durable reason to wait instead of continuing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitReason {
    NotActive,
    NoLease,
    PeerSession,
    UserInteraction,
    Approval,
    ExternalEvent,
    Dependency,
    Build,
    Runtime,
    Blocked,
    NoTask,
}

impl WaitReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotActive => "not_active",
            Self::NoLease => "no_lease",
            Self::PeerSession => "peer_session",
            Self::UserInteraction => "user_interaction",
            Self::Approval => "approval",
            Self::ExternalEvent => "external_event",
            Self::Dependency => "dependency",
            Self::Build => "build",
            Self::Runtime => "runtime",
            Self::Blocked => "blocked",
            Self::NoTask => "no_task",
        }
    }
}

/// A reason to stop continuation entirely.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopReason {
    Disabled,
    ExternalAuthority,
    NotAuthorized,
    Paused,
    Stalled,
    BudgetLimited,
    BudgetExhausted,
    Terminal,
}

impl StopReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::ExternalAuthority => "external_authority",
            Self::NotAuthorized => "not_authorized",
            Self::Paused => "paused",
            Self::Stalled => "stalled",
            Self::BudgetLimited => "budget_limited",
            Self::BudgetExhausted => "budget_exhausted",
            Self::Terminal => "terminal",
        }
    }
}

/// What the harness should do next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Continuation {
    /// Execute this ready task under the held lease.
    Continue { task: String, requirement: String },
    /// Every requirement is verified: run the completion audit.
    Verify,
    /// Wait for this durable condition; no model call is warranted.
    Wait { reason: WaitReason, detail: String },
    /// Stop until an explicit state change or authorization.
    Stop { reason: StopReason, detail: String },
}

impl Continuation {
    pub fn outcome(&self) -> &'static str {
        match self {
            Self::Continue { .. } => "continue",
            Self::Verify => "verify",
            Self::Wait { .. } => "wait",
            Self::Stop { .. } => "stop",
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Self::Continue { task, requirement } => {
                format!("continue {task} ({requirement})")
            }
            Self::Verify => "verify acceptance criteria".to_owned(),
            Self::Wait { reason, detail } => format!("wait {}: {detail}", reason.as_str()),
            Self::Stop { reason, detail } => format!("stop {}: {detail}", reason.as_str()),
        }
    }
}

/// Inputs to one continuation decision.
pub struct Request<'a> {
    pub goal: &'a Goal,
    pub snapshot: &'a EngineSnapshot,
    pub session: &'a str,
    pub config: &'a GoalConfig,
    /// True when unread peer mail or another user interaction is pending.
    pub pending_interaction: bool,
}

/// Decide whether to continue, and if not, exactly what to wait for.
pub fn decide(request: Request<'_>) -> Continuation {
    let Request {
        goal,
        snapshot,
        session,
        config,
        pending_interaction,
    } = request;

    if !config.enabled {
        return stop(StopReason::Disabled, "goals are disabled in configuration");
    }
    if config.continuation_authority == ContinuationAuthority::External {
        return stop(
            StopReason::ExternalAuthority,
            "a native runtime goal loop owns continuation for this session",
        );
    }
    match goal.status {
        GoalStatus::Active => {}
        GoalStatus::Verifying => return Continuation::Verify,
        GoalStatus::Waiting => {
            return waiting(
                WaitReason::ExternalEvent,
                goal.status_reason.as_deref().unwrap_or("goal is waiting"),
            );
        }
        GoalStatus::Blocked => {
            return waiting(
                WaitReason::Blocked,
                goal.status_reason.as_deref().unwrap_or("goal is blocked"),
            );
        }
        GoalStatus::Paused => return stop(StopReason::Paused, "goal is paused"),
        GoalStatus::Stalled => {
            return stop(
                StopReason::Stalled,
                "goal is stalled; resume explicitly after inspecting the cause",
            );
        }
        GoalStatus::BudgetLimited => {
            return stop(
                StopReason::BudgetLimited,
                "goal is budget-limited; an authorized budget increase is required",
            );
        }
        GoalStatus::Completed | GoalStatus::Cancelled => {
            return stop(StopReason::Terminal, "goal is terminal");
        }
        GoalStatus::Draft => {
            return stop(StopReason::NotAuthorized, "goal has not been activated");
        }
    }
    if goal.authorized_by.is_none() {
        return stop(StopReason::NotAuthorized, "no recorded user authorization");
    }
    match lease_state(goal, session) {
        LeaseState::Valid => {}
        LeaseState::Missing => {
            return waiting(WaitReason::NoLease, "acquire the goal execution lease");
        }
        LeaseState::Expired => {
            return waiting(WaitReason::NoLease, "the goal execution lease expired");
        }
        LeaseState::OtherSession(owner) => {
            return waiting(
                WaitReason::PeerSession,
                format!("goal lease is held by session {owner}"),
            );
        }
    }
    if goal.is_budget_exhausted() {
        return stop(
            StopReason::BudgetExhausted,
            "goal budget is exhausted; continuation would overspend",
        );
    }
    if pending_interaction {
        return waiting(
            WaitReason::UserInteraction,
            "a user or peer interaction is pending",
        );
    }
    if let Some(breaker) = super::progress::breaker(goal, config) {
        return stop(
            StopReason::Stalled,
            format!("circuit breaker open: {}", breaker.as_str()),
        );
    }

    let tasks: Vec<&Task> = tasks_for(snapshot, goal);
    if goal.requirements.is_empty() && tasks.is_empty() {
        return waiting(
            WaitReason::NoTask,
            "goal names no requirements; add requirements or acceptance criteria",
        );
    }
    if let Some(blocked) = tasks
        .iter()
        .find(|task| task_has_open_blocker(snapshot, task))
    {
        // A blocked task never blocks independent work, so only report it
        // when nothing else is ready.
        if ready_task(snapshot, goal, session).is_none() {
            return waiting(
                WaitReason::Blocked,
                format!("{} has an open blocker", blocked.id),
            );
        }
    }

    if let Some(task) = ready_task(snapshot, goal, session) {
        if let Some(wait) = goal
            .open_waits()
            .find(|wait| wait_blocks(wait.kind.as_str(), &wait.target, task))
        {
            return waiting(
                wait_reason(wait.kind),
                format!("waiting on {} {}", wait.kind.as_str(), wait.target),
            );
        }
        return Continuation::Continue {
            task: task.id.clone(),
            requirement: task.requirement.clone(),
        };
    }

    if let Some(open) = goal.open_waits().next() {
        return waiting(
            wait_reason(open.kind),
            format!("waiting on {} {}", open.kind.as_str(), open.target),
        );
    }
    if tasks.is_empty() {
        return waiting(
            WaitReason::NoTask,
            "no tasks exist for this goal; run `sync` after adding requirements",
        );
    }
    if tasks.iter().all(|task| task.status == TaskStatus::Verified) {
        return Continuation::Verify;
    }
    if let Some(in_progress) = tasks
        .iter()
        .find(|task| task.status == TaskStatus::InProgress)
    {
        return waiting(
            WaitReason::PeerSession,
            format!("{} is in progress", in_progress.id),
        );
    }
    waiting(
        WaitReason::Dependency,
        "no ready task; dependencies or verification are incomplete",
    )
}

fn stop(reason: StopReason, detail: impl Into<String>) -> Continuation {
    Continuation::Stop {
        reason,
        detail: detail.into(),
    }
}

fn waiting(reason: WaitReason, detail: impl Into<String>) -> Continuation {
    Continuation::Wait {
        reason,
        detail: detail.into(),
    }
}

fn wait_reason(kind: crate::model::WaitKind) -> WaitReason {
    use crate::model::WaitKind;
    match kind {
        WaitKind::Dependency => WaitReason::Dependency,
        WaitKind::PeerSession => WaitReason::PeerSession,
        WaitKind::Approval => WaitReason::Approval,
        WaitKind::ExternalEvent => WaitReason::ExternalEvent,
        WaitKind::Build => WaitReason::Build,
        WaitKind::Runtime => WaitReason::Runtime,
    }
}

enum LeaseState {
    Valid,
    Missing,
    Expired,
    OtherSession(String),
}

fn lease_state(goal: &Goal, session: &str) -> LeaseState {
    let Some(lease) = &goal.lease else {
        return LeaseState::Missing;
    };
    if lease.session != session {
        return LeaseState::OtherSession(lease.session.clone());
    }
    match parse_timestamp(&lease.expires_at) {
        Some(expires) if expires > jiff::Timestamp::now() => LeaseState::Valid,
        _ => LeaseState::Expired,
    }
}

fn tasks_for<'a>(snapshot: &'a EngineSnapshot, goal: &Goal) -> Vec<&'a Task> {
    snapshot
        .tasks
        .tasks
        .iter()
        .filter(|task| goal.requirements.contains(&task.requirement))
        .collect()
}

fn task_has_open_blocker(snapshot: &EngineSnapshot, task: &Task) -> bool {
    snapshot
        .blockers
        .open()
        .any(|blocker| blocker.task.as_deref() == Some(task.id.as_str()))
}

fn lease_held_by_peer(task: &Task, session: &str) -> bool {
    task.lease.as_ref().is_some_and(|lease| {
        lease.session != session
            && parse_timestamp(&lease.expires_at)
                .is_some_and(|expires| expires > jiff::Timestamp::now())
    })
}

/// Deterministically pick the highest-priority dependency-satisfied task.
pub fn ready_task<'a>(
    snapshot: &'a EngineSnapshot,
    goal: &Goal,
    session: &str,
) -> Option<&'a Task> {
    let mut ready: Vec<&Task> = tasks_for(snapshot, goal)
        .into_iter()
        .filter(|task| task.status == TaskStatus::Ready)
        .filter(|task| !task.execution_uncertain)
        .filter(|task| !task_has_open_blocker(snapshot, task))
        .filter(|task| !lease_held_by_peer(task, session))
        .filter(|task| {
            task.dependencies.iter().all(|dependency| {
                snapshot
                    .tasks
                    .by_id(dependency)
                    .is_some_and(|dep| dep.status == TaskStatus::Verified)
            })
        })
        .collect();
    ready.sort_by(|left, right| {
        left.priority
            .cmp(&right.priority)
            .then_with(|| left.id.cmp(&right.id))
    });
    ready.first().copied()
}

fn wait_blocks(kind: &str, target: &str, task: &Task) -> bool {
    matches!(kind, "approval" | "runtime" | "peer_session")
        || target == task.id
        || target == task.requirement
}
