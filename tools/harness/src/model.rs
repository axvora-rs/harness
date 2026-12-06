//! Serializable harness data model.
//!
//! Every persisted structure is versioned with `schema` so that future
//! migrations can be explicit instead of silently reinterpreting old state.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Current on-disk schema version for every harness document.
pub const SCHEMA: u32 = 1;

fn schema_default() -> u32 {
    SCHEMA
}

// ---------------------------------------------------------------------------
// Priorities and levels
// ---------------------------------------------------------------------------

/// Requirement and task priority. `P0` is the most important.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
#[serde(rename_all = "UPPERCASE")]
pub enum Priority {
    P0,
    #[default]
    P1,
    P2,
    P3,
}

impl Priority {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::P0 => "P0",
            Self::P1 => "P1",
            Self::P2 => "P2",
            Self::P3 => "P3",
        }
    }
}

/// Strength of verification evidence. Stronger levels subsume weaker ones.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceLevel {
    /// The implementation compiles.
    #[default]
    Compile,
    /// Unit tests pass.
    Unit,
    /// Integration tests pass against in-process or file-backed providers.
    Integration,
    /// Tests pass against a real external provider (database, broker, SMTP).
    RealProvider,
    /// Deployment, security review, and operational evidence exist.
    Production,
}

impl EvidenceLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Compile => "compile",
            Self::Unit => "unit",
            Self::Integration => "integration",
            Self::RealProvider => "real_provider",
            Self::Production => "production",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "compile" => Some(Self::Compile),
            "unit" => Some(Self::Unit),
            "integration" => Some(Self::Integration),
            "real_provider" | "real-provider" => Some(Self::RealProvider),
            "production" => Some(Self::Production),
            _ => None,
        }
    }
}

/// Quality gate tier.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum GateTier {
    #[default]
    Fast,
    Standard,
    Security,
    Deep,
    Release,
}

impl GateTier {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "fast" => Some(Self::Fast),
            "standard" => Some(Self::Standard),
            "security" => Some(Self::Security),
            "deep" => Some(Self::Deep),
            "release" => Some(Self::Release),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Requirements
// ---------------------------------------------------------------------------

/// Lifecycle of an approved requirement inside the registry.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum RequirementStatus {
    #[default]
    Active,
    Deferred,
    Retired,
}

/// One approved AXVORA requirement.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Requirement {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub priority: Priority,
    #[serde(default)]
    pub dependencies: Vec<String>,
    #[serde(default)]
    pub acceptance: Vec<String>,
    #[serde(default)]
    pub implementation: Vec<String>,
    /// Additional source files that influence this implementation, such as
    /// shared contracts or provider adapters outside its owning crate.
    #[serde(default)]
    pub source_dependencies: Vec<String>,
    #[serde(default)]
    pub docs: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub gates: Vec<String>,
    #[serde(default)]
    pub required_level: EvidenceLevel,
    #[serde(default)]
    pub limitations: Vec<String>,
    #[serde(default)]
    pub status: RequirementStatus,
    /// Imported claim from `docs/implementation-status.md`. Context only; it is
    /// never treated as verification evidence.
    #[serde(default)]
    pub baseline: Option<String>,
}

/// The complete requirements registry.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct RequirementsFile {
    #[serde(default = "schema_default")]
    pub schema: u32,
    #[serde(default)]
    pub requirements: Vec<Requirement>,
}

impl RequirementsFile {
    pub fn by_id(&self, id: &str) -> Option<&Requirement> {
        self.requirements
            .iter()
            .find(|requirement| requirement.id == id)
    }

    pub fn index_of(&self, id: &str) -> Option<usize> {
        self.requirements
            .iter()
            .position(|requirement| requirement.id == id)
    }
}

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
    #[serde(default)]
    pub last_failure: Option<Failure>,
    #[serde(default)]
    pub notes: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
}

fn default_max_attempts() -> u32 {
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

// ---------------------------------------------------------------------------
// Quality gates
// ---------------------------------------------------------------------------

/// One executable quality gate.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Gate {
    pub id: String,
    #[serde(default)]
    pub tier: GateTier,
    #[serde(default)]
    pub description: String,
    pub command: Vec<String>,
    #[serde(default)]
    pub scope: VerificationScope,
    #[serde(default)]
    pub level: EvidenceLevel,
    #[serde(default)]
    pub timeout_secs: Option<u64>,
    /// Fail when the output reports skipped or ignored tests.
    #[serde(default)]
    pub forbid_skips: bool,
    #[serde(default)]
    pub required: bool,
}

/// All configured gates.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct GatesFile {
    #[serde(default = "schema_default")]
    pub schema: u32,
    #[serde(default)]
    pub gates: Vec<Gate>,
}

impl GatesFile {
    pub fn by_id(&self, id: &str) -> Option<&Gate> {
        self.gates.iter().find(|gate| gate.id == id)
    }

    pub fn by_tier(&self, tier: GateTier) -> impl Iterator<Item = &Gate> {
        self.gates.iter().filter(move |gate| gate.tier == tier)
    }
}

// ---------------------------------------------------------------------------
// Evidence
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EvidenceStatus {
    #[default]
    Pass,
    Fail,
    Blocked,
}

/// Scope of a quality gate and the claim its result can support.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum VerificationScope {
    #[default]
    Component,
    Workspace,
    Integration,
    Release,
}

/// Verification state independent from implementation lifecycle.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum VerificationStatus {
    #[default]
    Unverified,
    ComponentVerified,
    WorkspaceVerified,
    IntegrationBlocked,
    Failed,
    ReleaseVerified,
}

impl VerificationStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unverified => "UNVERIFIED",
            Self::ComponentVerified => "COMPONENT_VERIFIED",
            Self::WorkspaceVerified => "WORKSPACE_VERIFIED",
            Self::IntegrationBlocked => "INTEGRATION_BLOCKED",
            Self::Failed => "FAILED",
            Self::ReleaseVerified => "RELEASE_VERIFIED",
        }
    }
}

/// Source fingerprint captured when evidence was produced.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Fingerprint {
    #[serde(default)]
    pub revision: Option<String>,
    #[serde(default)]
    pub files: BTreeMap<String, String>,
    #[serde(default)]
    pub digest: String,
}

/// Machine-generated evidence summary.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct EvidenceSummary {
    #[serde(default)]
    pub tests_run: Option<u64>,
    #[serde(default)]
    pub tests_passed: Option<u64>,
    #[serde(default)]
    pub skipped: Option<u64>,
    #[serde(default)]
    pub notes: Vec<String>,
}

/// One immutable verification record.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct EvidenceRecord {
    #[serde(default = "schema_default")]
    pub schema: u32,
    pub id: String,
    pub requirement: String,
    pub task: String,
    pub gate: String,
    #[serde(default)]
    pub scope: VerificationScope,
    #[serde(default)]
    pub level: EvidenceLevel,
    pub command: Vec<String>,
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub status: EvidenceStatus,
    pub started_at: String,
    pub finished_at: String,
    pub duration_ms: u64,
    #[serde(default)]
    pub tool_versions: BTreeMap<String, String>,
    #[serde(default)]
    pub fingerprint: Fingerprint,
    #[serde(default)]
    pub summary: EvidenceSummary,
    #[serde(default)]
    pub artifacts: Vec<String>,
    #[serde(default)]
    pub limitations: Vec<String>,
    #[serde(default)]
    pub output_tail: String,
}

// ---------------------------------------------------------------------------
// Skills
// ---------------------------------------------------------------------------

/// One reviewed skill available to the router.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SkillEntry {
    pub name: String,
    pub source: String,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub compatibility: Vec<String>,
    #[serde(default)]
    pub activation: Vec<String>,
    #[serde(default)]
    pub review: String,
    #[serde(default)]
    pub limitations: Vec<String>,
}

/// Tag-to-skill routing rule.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SkillRoute {
    pub tag: String,
    pub skills: Vec<String>,
}

/// Reviewed skill inventory plus routing table.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SkillLock {
    #[serde(default = "schema_default")]
    pub schema: u32,
    #[serde(default)]
    pub skills: Vec<SkillEntry>,
    #[serde(default)]
    pub routes: Vec<SkillRoute>,
}

// ---------------------------------------------------------------------------
// Lessons
// ---------------------------------------------------------------------------

/// A durable engineering lesson produced by a confirmed failure.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Lesson {
    pub id: String,
    pub created_at: String,
    #[serde(default)]
    pub task: Option<String>,
    #[serde(default)]
    pub requirement: Option<String>,
    pub summary: String,
    #[serde(default)]
    pub root_cause: String,
    #[serde(default)]
    pub guardrail: String,
    #[serde(default)]
    pub status: String,
}

/// All recorded lessons.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct LessonsFile {
    #[serde(default = "schema_default")]
    pub schema: u32,
    #[serde(default)]
    pub lessons: Vec<Lesson>,
}

// ---------------------------------------------------------------------------
// Harness configuration
// ---------------------------------------------------------------------------

/// Execution limits and concurrency settings.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ExecutionConfig {
    #[serde(default = "default_timeout_secs")]
    pub default_timeout_secs: u64,
    #[serde(default = "default_max_attempts")]
    pub max_attempts: u32,
    #[serde(default = "default_lease_secs")]
    pub lease_secs: u64,
    #[serde(default = "default_session_budget")]
    pub max_tasks_per_session: u32,
    #[serde(default = "default_lock_timeout_ms")]
    pub lock_timeout_ms: u64,
    #[serde(default = "default_stale_lock_secs")]
    pub stale_lock_secs: u64,
    #[serde(default = "default_worktree_root")]
    pub worktree_root: String,
}

fn default_timeout_secs() -> u64 {
    1800
}
fn default_lease_secs() -> u64 {
    3600
}
fn default_session_budget() -> u32 {
    20
}
fn default_lock_timeout_ms() -> u64 {
    10_000
}
fn default_stale_lock_secs() -> u64 {
    300
}
fn default_worktree_root() -> String {
    "../.axvora-worktrees".to_owned()
}

impl Default for ExecutionConfig {
    fn default() -> Self {
        Self {
            default_timeout_secs: default_timeout_secs(),
            max_attempts: default_max_attempts(),
            lease_secs: default_lease_secs(),
            max_tasks_per_session: default_session_budget(),
            lock_timeout_ms: default_lock_timeout_ms(),
            stale_lock_secs: default_stale_lock_secs(),
            worktree_root: default_worktree_root(),
        }
    }
}

/// Evidence retention settings.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct EvidenceConfig {
    #[serde(default = "default_retention_days")]
    pub retention_days: u64,
    #[serde(default = "default_output_tail_lines")]
    pub output_tail_lines: usize,
}

fn default_retention_days() -> u64 {
    90
}
fn default_output_tail_lines() -> usize {
    80
}

impl Default for EvidenceConfig {
    fn default() -> Self {
        Self {
            retention_days: default_retention_days(),
            output_tail_lines: default_output_tail_lines(),
        }
    }
}

/// Portable description of one agent integration.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct AgentAdapter {
    #[serde(default)]
    pub entrypoint: String,
    #[serde(default)]
    pub resume: String,
    #[serde(default)]
    pub delegation: String,
    #[serde(default)]
    pub notes: Vec<String>,
}

/// Root harness configuration.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct HarnessConfig {
    #[serde(default = "schema_default")]
    pub schema: u32,
    #[serde(default = "default_project")]
    pub project: String,
    #[serde(default)]
    pub execution: ExecutionConfig,
    #[serde(default)]
    pub evidence: EvidenceConfig,
    #[serde(default)]
    pub agents: BTreeMap<String, AgentAdapter>,
}

fn default_project() -> String {
    "AXVORA".to_owned()
}

impl Default for HarnessConfig {
    fn default() -> Self {
        Self {
            schema: SCHEMA,
            project: default_project(),
            execution: ExecutionConfig::default(),
            evidence: EvidenceConfig::default(),
            agents: BTreeMap::new(),
        }
    }
}
