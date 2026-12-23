use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::collaboration::CollaborationState;
use super::schema_default;
use super::{Priority, VerificationStatus};

// ---------------------------------------------------------------------------
// Tasks
// ---------------------------------------------------------------------------

/// Task lifecycle states.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TaskStatus {
    #[default]
    Pending,
    Ready,
    InProgress,
    Implemented,
    ReviewRequired,
    Verifying,
    Verified,
    Failed,
    Blocked,
}

impl TaskStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "PENDING",
            Self::Ready => "READY",
            Self::InProgress => "IN_PROGRESS",
            Self::Implemented => "IMPLEMENTED",
            Self::ReviewRequired => "REVIEW_REQUIRED",
            Self::Verifying => "VERIFYING",
            Self::Verified => "VERIFIED",
            Self::Failed => "FAILED",
            Self::Blocked => "BLOCKED",
        }
    }

    /// Enforced transition graph. Anything not listed here is rejected.
    pub fn can_transition_to(self, next: Self) -> bool {
        use TaskStatus::{
            Blocked, Failed, Implemented, InProgress, Pending, Ready, ReviewRequired, Verified,
            Verifying,
        };
        matches!(
            (self, next),
            (Pending, Ready)
                | (Pending, Blocked)
                | (Ready, InProgress)
                | (Ready, Failed)
                | (Ready, Blocked)
                | (InProgress, Implemented)
                | (InProgress, Failed)
                | (InProgress, Blocked)
                | (InProgress, Ready)
                | (Implemented, ReviewRequired)
                | (Implemented, Failed)
                | (ReviewRequired, Verifying)
                | (ReviewRequired, Failed)
                | (Verifying, Verified)
                | (Verifying, Failed)
                | (Failed, Ready)
                | (Failed, Pending)
                | (Failed, Blocked)
                | (Blocked, Ready)
                | (Blocked, Pending)
                // Evidence invalidation reopens a verified task.
                | (Verified, Ready)
                | (Verified, Pending)
        )
    }
}

/// Failure classification used for retries and reporting.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
    Compilation,
    Test,
    Architecture,
    Security,
    Dependency,
    Infrastructure,
    Permissions,
    Credentials,
    Flaky,
    Resource,
    Interrupted,
    Review,
}

impl FailureKind {
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "compilation" => Self::Compilation,
            "test" => Self::Test,
            "architecture" => Self::Architecture,
            "security" => Self::Security,
            "dependency" => Self::Dependency,
            "infrastructure" => Self::Infrastructure,
            "permissions" => Self::Permissions,
            "credentials" => Self::Credentials,
            "flaky" => Self::Flaky,
            "resource" => Self::Resource,
            "interrupted" => Self::Interrupted,
            "review" => Self::Review,
            _ => return None,
        })
    }
}

/// An execution lease that prevents two sessions from owning one task.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Lease {
    pub session: String,
    pub acquired_at: String,
    pub expires_at: String,
    #[serde(default)]
    pub worktree_path: Option<String>,
    /// Monotonic fencing token: incremented on every (re-)acquisition.
    /// Commits must present the current epoch; stale epochs are refused.
    #[serde(default)]
    pub epoch: u64,
}

/// Recorded failure for a task attempt.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Failure {
    pub at: String,
    pub kind: FailureKind,
    pub message: String,
    #[serde(default)]
    pub evidence: Vec<String>,
}

/// A dependency-aware unit of work.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Task {
    pub id: String,
    pub requirement: String,
    pub title: String,
    #[serde(default)]
    pub priority: Priority,
    #[serde(default)]
    pub status: TaskStatus,
    /// Implementation lifecycle and verification outcome are tracked
    /// independently; workspace failures do not erase component evidence.
    #[serde(default)]
    pub verification_status: VerificationStatus,
    #[serde(default)]
    pub dependencies: Vec<String>,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub lease: Option<Lease>,
    #[serde(default)]
    pub attempts: u32,
    #[serde(default = "default_max_attempts")]
    pub max_attempts: u32,
    /// Source of fencing epochs for this task (never decreases).
    #[serde(default)]
    pub lease_counter: u64,
    /// True after expiry recovery of an interrupted IN_PROGRESS task:
    /// the previous attempt may have produced unknown side effects.
    /// Auto-scheduling never picks such tasks; explicit start/retry
    /// acknowledges the uncertainty by clearing the flag.
    #[serde(default)]
    pub execution_uncertain: bool,
    #[serde(default)]
    pub last_failure: Option<Failure>,
    #[serde(default)]
    pub notes: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
}

pub(super) fn default_max_attempts() -> u32 {
    3
}

/// The complete task registry.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct TasksFile {
    #[serde(default = "schema_default")]
    pub schema: u32,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub tasks: Vec<Task>,
}

impl TasksFile {
    pub fn by_id(&self, id: &str) -> Option<&Task> {
        self.tasks.iter().find(|task| task.id == id)
    }

    pub fn by_id_mut(&mut self, id: &str) -> Option<&mut Task> {
        self.tasks.iter_mut().find(|task| task.id == id)
    }

    pub fn by_requirement(&self, requirement: &str) -> Option<&Task> {
        self.tasks
            .iter()
            .find(|task| task.requirement == requirement)
    }
}

// ---------------------------------------------------------------------------
// Session state
// ---------------------------------------------------------------------------

/// One agent or human session.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SessionInfo {
    pub id: String,
    #[serde(default)]
    pub agent: Option<String>,
    pub started_at: String,
    pub last_seen: String,
}

/// Persistent harness state shared by every session.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct StateFile {
    #[serde(default = "schema_default")]
    pub schema: u32,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub registry_hash: String,
    #[serde(default)]
    pub registry_ids: Vec<String>,
    /// Per-requirement content hash, used to detect weakened or edited
    /// requirements and invalidate their verification evidence.
    #[serde(default)]
    pub registry_entries: BTreeMap<String, String>,
    #[serde(default)]
    pub session: Option<SessionInfo>,
    /// Concurrent sessions keyed by the caller-supplied agent identity.
    #[serde(default)]
    pub sessions: BTreeMap<String, SessionInfo>,
    #[serde(default)]
    pub active_task: Option<String>,
    /// Active task per session id; `active_task` is retained for old readers.
    #[serde(default)]
    pub active_tasks: BTreeMap<String, String>,
    #[serde(default)]
    pub tasks_completed_this_session: u32,
    #[serde(default)]
    pub completed_by_session: BTreeMap<String, u32>,
    #[serde(default)]
    pub last_command: Option<String>,
    pub updated_at: String,
}

/// Full on-disk state including additive collaboration/goals (0.2.1+).
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct StateDocument {
    #[serde(flatten)]
    pub core: StateFile,
    /// Cross-session coordination committed atomically with tasks/state.
    #[serde(default)]
    pub collaboration: CollaborationState,
    /// Persistent goal state committed atomically with tasks/state.
    #[serde(default)]
    pub goals: super::GoalsState,
}

impl StateDocument {
    pub fn to_public(&self) -> StateFile {
        self.core.clone()
    }
}

impl std::ops::Deref for StateDocument {
    type Target = StateFile;
    fn deref(&self) -> &Self::Target {
        &self.core
    }
}

impl std::ops::DerefMut for StateDocument {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.core
    }
}

// ---------------------------------------------------------------------------
// Blockers
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum BlockerKind {
    #[default]
    Infrastructure,
    Credentials,
    Permissions,
    External,
    Decision,
    Dependency,
    Resource,
    Flaky,
}

impl BlockerKind {
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "infrastructure" => Self::Infrastructure,
            "credentials" => Self::Credentials,
            "permissions" => Self::Permissions,
            "external" => Self::External,
            "decision" => Self::Decision,
            "dependency" => Self::Dependency,
            "resource" => Self::Resource,
            "flaky" => Self::Flaky,
            _ => return None,
        })
    }
}

/// A reason work cannot proceed that is outside the agent's control.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Blocker {
    pub id: String,
    #[serde(default)]
    pub task: Option<String>,
    pub kind: BlockerKind,
    pub reason: String,
    pub created_at: String,
    #[serde(default)]
    pub cleared_at: Option<String>,
}

/// All known blockers, including cleared history.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct BlockersFile {
    #[serde(default = "schema_default")]
    pub schema: u32,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub blockers: Vec<Blocker>,
}

impl BlockersFile {
    pub fn open(&self) -> impl Iterator<Item = &Blocker> {
        self.blockers
            .iter()
            .filter(|blocker| blocker.cleared_at.is_none())
    }
}
