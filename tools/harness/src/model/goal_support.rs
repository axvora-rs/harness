//! Goal coordination records: leases, participants, waits, blockers,
//! checkpoints, progress, and completion claims.
//!
//! Goal leases mirror the task lease shape in [`super::tasks`] (session,
//! expiry, monotonic fencing epoch) so both layers have one fencing model.
//! Wait conditions are durable events, not polling intervals: a waiter is
//! satisfied by an explicit state change, never by the passage of time.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::schema_default;
use crate::model::BlockerKind;

/// Exclusive authority to continue one goal from one session.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct GoalLease {
    pub session: String,
    pub acquired_at: String,
    pub expires_at: String,
    /// Monotonic fencing token: incremented on every re-acquisition.
    #[serde(default)]
    pub epoch: u64,
}

/// Why a session contributes to a goal.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum GoalRole {
    #[default]
    Contributor,
    Owner,
    Observer,
}

impl GoalRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Contributor => "contributor",
            Self::Owner => "owner",
            Self::Observer => "observer",
        }
    }
}

/// One session's membership in a shared goal.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct GoalParticipant {
    pub session: String,
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub role: GoalRole,
    pub joined_at: String,
    pub last_seen: String,
}

/// A durable reason to wait. Satisfied by an event (`wake`), never by
/// re-reading unchanged state.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum WaitKind {
    #[default]
    Dependency,
    PeerSession,
    Approval,
    ExternalEvent,
    Build,
    Runtime,
}

impl WaitKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dependency => "dependency",
            Self::PeerSession => "peer_session",
            Self::Approval => "approval",
            Self::ExternalEvent => "external_event",
            Self::Build => "build",
            Self::Runtime => "runtime",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "dependency" => Self::Dependency,
            "peer_session" | "peer" => Self::PeerSession,
            "approval" => Self::Approval,
            "external_event" | "external" => Self::ExternalEvent,
            "build" => Self::Build,
            "runtime" => Self::Runtime,
            _ => return None,
        })
    }
}

/// One durable wait condition.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct WaitCondition {
    pub id: String,
    pub kind: WaitKind,
    /// Stable identity of what is awaited, e.g. a task or session id.
    pub target: String,
    #[serde(default)]
    pub reason: String,
    pub created_at: String,
    #[serde(default)]
    pub deadline: Option<String>,
    #[serde(default)]
    pub satisfied_at: Option<String>,
    /// Event that satisfied the wait, for deduplication and audit.
    #[serde(default)]
    pub satisfied_by: Option<String>,
}

impl WaitCondition {
    pub fn is_open(&self) -> bool {
        self.satisfied_at.is_none()
    }
}

/// A goal-scoped blocker, distinct from task blockers but sharing kinds.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct GoalBlocker {
    pub id: String,
    #[serde(default)]
    pub kind: BlockerKind,
    pub reason: String,
    #[serde(default)]
    pub requirement: Option<String>,
    pub created_at: String,
    #[serde(default)]
    pub cleared_at: Option<String>,
}

impl GoalBlocker {
    pub fn is_open(&self) -> bool {
        self.cleared_at.is_none()
    }
}

/// Durable progress checkpoint, written before a session hands off.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct GoalCheckpoint {
    pub id: String,
    pub session: String,
    pub summary: String,
    pub status: super::GoalStatus,
    pub fingerprint: String,
    #[serde(default)]
    pub completed_tasks: Vec<String>,
    #[serde(default)]
    pub open_blockers: Vec<String>,
    pub created_at: String,
}

/// The last evaluated continuation round.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct GoalRound {
    pub at: String,
    pub fingerprint: String,
    /// `continue`, `wait`, `failed`, `verified`, or `stop`.
    pub outcome: String,
    #[serde(default)]
    pub task: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
}

/// Progress bookkeeping used to detect stagnation from authoritative state,
/// never from tool-call counts, output length, or model assertions.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct GoalProgress {
    #[serde(default)]
    pub fingerprint: String,
    #[serde(default)]
    pub last_progress_at: String,
    #[serde(default)]
    pub no_progress_rounds: u32,
    #[serde(default)]
    pub consecutive_failures: u32,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub last_round: Option<GoalRound>,
}

/// State of one goal execution attempt.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionStatus {
    /// Intent and budget hold exist; the task has not started yet.
    #[default]
    Prepared,
    /// The task lease is held and work may be running.
    Running,
    Succeeded,
    Failed,
    /// The owning session disappeared or its lease expired.
    Interrupted,
}

impl ExecutionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Prepared => "prepared",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Interrupted => "interrupted",
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::Interrupted)
    }
}

/// One durable execution attempt linking a prompt, a budget hold, a task
/// lease, and a session. Written before the task starts so a crash between
/// reservation and execution is recoverable.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct GoalExecution {
    pub id: String,
    pub task: String,
    pub session: String,
    pub lease_epoch: u64,
    #[serde(default)]
    pub task_epoch: u64,
    #[serde(default)]
    pub reservation: Option<String>,
    pub prompt: String,
    pub started_at: String,
    #[serde(default)]
    pub finished_at: Option<String>,
    #[serde(default)]
    pub status: ExecutionStatus,
    #[serde(default)]
    pub usage_entry: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

/// Provenance for one generated continuation prompt. Prompt text is exported
/// separately; only its hash, selection metadata, and validation outcome are
/// persisted in the goal.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct GoalPromptRecord {
    pub id: String,
    pub session: String,
    #[serde(default)]
    pub task: Option<String>,
    pub goal_revision: u64,
    pub fingerprint: String,
    #[serde(default)]
    pub skills: Vec<String>,
    /// Versioned routing evidence. Absent in records written before routing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing: Option<RoutingEvidence>,
    pub valid: bool,
    pub text_sha256: String,
    pub text_chars: usize,
    pub generated_at: String,
}

fn routing_schema() -> u32 {
    1
}

/// Minimal, bounded routing provenance persisted with a prompt record.
///
/// It contains identities, reason codes, and revisions only: no prompt text,
/// tool schemas, credentials, or model output.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct RoutingEvidence {
    #[serde(default = "routing_schema")]
    pub schema: u32,
    #[serde(default)]
    pub stage: String,
    #[serde(default)]
    pub catalog_revision: String,
    #[serde(default)]
    pub policy_revision: String,
    #[serde(default)]
    pub short_circuited: bool,
    #[serde(default)]
    pub selected: Vec<String>,
    #[serde(default)]
    pub rejected: Vec<String>,
    #[serde(default)]
    pub reasons: Vec<String>,
    #[serde(default)]
    pub budget_tokens: usize,
    #[serde(default)]
    pub estimated_tokens: usize,
}

impl Default for RoutingEvidence {
    fn default() -> Self {
        Self {
            schema: routing_schema(),
            stage: String::new(),
            catalog_revision: String::new(),
            policy_revision: String::new(),
            short_circuited: false,
            selected: Vec::new(),
            rejected: Vec::new(),
            reasons: Vec::new(),
            budget_tokens: 0,
            estimated_tokens: 0,
        }
    }
}

/// Deterministic completion claim. Advisory review never sets this.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct CompletionClaim {
    pub claimed_at: String,
    pub claimed_by: String,
    pub fingerprint: String,
    #[serde(default)]
    pub criteria: BTreeMap<String, String>,
}

/// Goal-level documents persisted with the harness snapshot.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct GoalsState {
    #[serde(default = "schema_default")]
    pub schema: u32,
    #[serde(default)]
    pub next_sequence: u64,
    #[serde(default)]
    pub goals: Vec<super::Goal>,
    #[serde(default)]
    pub updated_at: String,
}

impl Default for GoalsState {
    fn default() -> Self {
        Self {
            schema: super::SCHEMA,
            next_sequence: 0,
            goals: Vec::new(),
            updated_at: String::new(),
        }
    }
}

impl GoalsState {
    pub fn by_id(&self, id: &str) -> Option<&super::Goal> {
        self.goals.iter().find(|goal| goal.id == id)
    }

    pub fn by_id_mut(&mut self, id: &str) -> Option<&mut super::Goal> {
        self.goals.iter_mut().find(|goal| goal.id == id)
    }

    pub fn next_id(&mut self, stamp: &str) -> String {
        self.next_tagged_id("G", stamp)
    }

    /// Monotonic id for auxiliary goal records (waits, checkpoints, blockers).
    pub fn next_tagged_id(&mut self, prefix: &str, stamp: &str) -> String {
        self.next_sequence = self.next_sequence.saturating_add(1);
        format!("{prefix}-{stamp}-{}", self.next_sequence)
    }

    /// Bound deleted wait history on one goal. Open waits are always kept.
    pub fn prune_waits(&mut self, id: &str, max_closed: usize) {
        if let Some(goal) = self.by_id_mut(id) {
            let closed = goal.waits.iter().filter(|wait| !wait.is_open()).count();
            let mut drop = closed.saturating_sub(max_closed);
            goal.waits.retain(|wait| {
                if wait.is_open() || drop == 0 {
                    return true;
                }
                drop -= 1;
                false
            });
        }
    }
}
