//! Reusable knowledge artifacts: skills, recipes, facts, failure patterns,
//! and architecture constraints, each with provenance and a lifecycle.

use serde::{Deserialize, Serialize};

use super::model::{LEARNING_SCHEMA, LifecycleState, Scope};
use super::record::{Applicability, sort_dedup};

/// Who produced a knowledge mutation.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Actor {
    User,
    Agent,
    Curator,
}

impl Actor {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Agent => "agent",
            Self::Curator => "curator",
        }
    }
}

/// What kind of reusable knowledge an artifact carries.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactKind {
    Skill,
    Recipe,
    Fact,
    FailurePattern,
    ArchitectureConstraint,
}

impl ArtifactKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Skill => "skill",
            Self::Recipe => "recipe",
            Self::Fact => "fact",
            Self::FailurePattern => "failure_pattern",
            Self::ArchitectureConstraint => "architecture_constraint",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "skill" => Self::Skill,
            "recipe" => Self::Recipe,
            "fact" => Self::Fact,
            "failure_pattern" | "failure" => Self::FailurePattern,
            "architecture_constraint" | "architecture" => Self::ArchitectureConstraint,
            _ => return None,
        })
    }
}

/// Traceable origin of an artifact.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Provenance {
    pub experience_ids: Vec<String>,
    pub source_task: String,
    pub repository_revision: String,
    pub axvora_version: String,
    pub evidence_ids: Vec<String>,
    pub created_by: Actor,
    /// Upstream implementation this knowledge adapted, when applicable.
    #[serde(default)]
    pub origin: Option<String>,
    #[serde(default)]
    pub license: Option<String>,
}

impl Provenance {
    pub fn is_complete(&self) -> bool {
        !self.experience_ids.is_empty()
            && !self.source_task.trim().is_empty()
            && !self.repository_revision.trim().is_empty()
            && !self.axvora_version.trim().is_empty()
            && !self.evidence_ids.is_empty()
    }
}

/// How a learned skill patch is applied.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SkillAction {
    Create,
    AppendSection,
    ReplaceSection,
}

impl SkillAction {
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "create" => Self::Create,
            "append_section" | "append" => Self::AppendSection,
            "replace_section" | "replace" => Self::ReplaceSection,
            _ => return None,
        })
    }
}

/// A staged change to an Agent Skills package. Never applied automatically.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SkillProposal {
    /// Lowercase-hyphen skill id, resolved under the configured skills dir.
    pub target: String,
    pub action: SkillAction,
    #[serde(default)]
    pub section: Option<String>,
    pub content: String,
}

/// A reusable AXVORA implementation recipe.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct Recipe {
    /// Stable catalog id; derived from the name when absent.
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    pub when_to_use: String,
    #[serde(default)]
    pub capability_ids: Vec<String>,
    #[serde(default)]
    pub skills: Vec<String>,
    #[serde(default)]
    pub steps: Vec<String>,
    #[serde(default)]
    pub code_sketch: String,
    #[serde(default)]
    pub test_command: String,
    #[serde(default)]
    pub security_notes: Vec<String>,
    #[serde(default)]
    pub architecture: Vec<String>,
    #[serde(default)]
    pub config: Vec<String>,
    #[serde(default)]
    pub template_dir: Option<String>,
    #[serde(default)]
    pub acceptance: Vec<String>,
    /// Why this recipe is generalizable and contains no application-specific
    /// confidential logic.
    #[serde(default)]
    pub generalization_notes: String,
}

impl Recipe {
    pub fn normalize(&mut self) {
        sort_dedup(&mut self.capability_ids);
        sort_dedup(&mut self.skills);
        sort_dedup(&mut self.security_notes);
        sort_dedup(&mut self.architecture);
        sort_dedup(&mut self.config);
        sort_dedup(&mut self.acceptance);
    }

    /// Catalog id, derived from the name when not supplied.
    pub fn catalog_id(&self) -> String {
        self.id.clone().unwrap_or_else(|| slug(&self.name))
    }
}

fn slug(value: &str) -> String {
    let mut out = String::new();
    for ch in value.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_owned()
}

/// Deterministic validation attached to an artifact.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ArtifactValidation {
    /// Quality-gate ids that must have passing evidence for the source task.
    #[serde(default)]
    pub required_gates: Vec<String>,
    #[serde(default)]
    pub compilation: Option<bool>,
    #[serde(default)]
    pub tests: Option<bool>,
    #[serde(default)]
    pub security: Option<bool>,
    #[serde(default)]
    pub architecture: Option<bool>,
    #[serde(default)]
    pub evidence_ids: Vec<String>,
    #[serde(default)]
    pub validated_at: Option<String>,
    #[serde(default)]
    pub failures: Vec<String>,
}

impl ArtifactValidation {
    pub fn complete(&self) -> bool {
        self.compilation == Some(true)
            && self.tests == Some(true)
            && self.security == Some(true)
            && self.architecture == Some(true)
            && !self.required_gates.is_empty()
    }
}

/// Explicit approval record. `actor` is asserted by the local caller; it is
/// not an authenticated identity. The real trust boundary is the OS account
/// that can write `.harness/learning`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Approval {
    pub actor: String,
    pub rationale: String,
    pub approved_at: String,
}

/// Measured effect of retrieving and applying an artifact.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct Effectiveness {
    #[serde(default)]
    pub retrievals: u64,
    #[serde(default)]
    pub applications: u64,
    #[serde(default)]
    pub successes: u64,
    #[serde(default)]
    pub failures: u64,
    #[serde(default)]
    pub last_used_at: Option<String>,
    #[serde(default)]
    pub tokens_spent: u64,
    #[serde(default)]
    pub tokens_saved: u64,
}

impl Effectiveness {
    /// Laplace-smoothed success rate; `None` before any application.
    pub fn success_rate(&self) -> Option<f32> {
        let total = self.successes.saturating_add(self.failures);
        if total == 0 {
            return None;
        }
        Some(self.successes as f32 / total as f32)
    }

    pub fn record_application(&mut self, success: bool, tokens_saved: u64, at: &str) {
        self.applications = self.applications.saturating_add(1);
        if success {
            self.successes = self.successes.saturating_add(1);
        } else {
            self.failures = self.failures.saturating_add(1);
        }
        self.tokens_saved = self.tokens_saved.saturating_add(tokens_saved);
        self.last_used_at = Some(at.to_owned());
    }
}

/// Why an artifact was excluded from retrieval.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Quarantine {
    pub reason: String,
    pub at: String,
    pub by: Actor,
}

/// One versioned piece of learned knowledge.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct KnowledgeArtifact {
    #[serde(default = "schema")]
    pub schema: u32,
    pub id: String,
    pub kind: ArtifactKind,
    pub title: String,
    pub summary: String,
    pub content: String,
    pub provenance: Provenance,
    #[serde(default)]
    pub applicability: Applicability,
    pub scope: Scope,
    #[serde(default)]
    pub state: LifecycleState,
    #[serde(default = "one")]
    pub revision: u64,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub supersedes: Vec<String>,
    #[serde(default)]
    pub superseded_by: Option<String>,
    #[serde(default)]
    pub validation: ArtifactValidation,
    #[serde(default)]
    pub approval: Option<Approval>,
    #[serde(default)]
    pub effectiveness: Effectiveness,
    #[serde(default)]
    pub quarantine: Option<Quarantine>,
    #[serde(default)]
    pub revalidate_after: Option<String>,
    #[serde(default)]
    pub expires_at: Option<String>,
    pub fingerprint: String,
    #[serde(default)]
    pub skill: Option<SkillProposal>,
    #[serde(default)]
    pub recipe: Option<Recipe>,
}

fn schema() -> u32 {
    LEARNING_SCHEMA
}
fn one() -> u64 {
    1
}

impl KnowledgeArtifact {
    pub fn normalize(&mut self) {
        self.applicability.normalize();
        sort_dedup(&mut self.supersedes);
        if let Some(recipe) = &mut self.recipe {
            recipe.normalize();
        }
        self.validation.required_gates.sort();
        self.validation.required_gates.dedup();
        self.validation.evidence_ids.sort();
        self.validation.evidence_ids.dedup();
        self.validation.failures.sort();
        self.validation.failures.dedup();
    }

    /// Evidence and approval are both mandatory before activation. Recipes
    /// additionally need every verification dimension.
    pub fn can_activate(&self) -> bool {
        self.state == LifecycleState::Approved
            && self.approval.is_some()
            && self.validation.validated_at.is_some()
            && self.provenance.is_complete()
            && (self.kind != ArtifactKind::Recipe || self.validation.complete())
    }

    pub fn is_visible_to(&self, project: &str) -> bool {
        self.scope.visible_in(project)
    }

    /// Rank contribution from measured effect, never from optimism.
    pub fn effectiveness_score(&self) -> f32 {
        let rate = self.effectiveness.success_rate().unwrap_or(0.5);
        let volume = (self.effectiveness.applications as f32).ln_1p();
        (rate - 0.5) * 4.0 + volume.min(2.0)
    }
}

/// Persisted artifact catalog.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ArtifactStore {
    #[serde(default = "schema")]
    pub schema: u32,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub artifacts: Vec<KnowledgeArtifact>,
}

impl Default for ArtifactStore {
    fn default() -> Self {
        Self {
            schema: LEARNING_SCHEMA,
            revision: 0,
            updated_at: String::new(),
            artifacts: Vec::new(),
        }
    }
}

impl ArtifactStore {
    pub fn by_id(&self, id: &str) -> Option<&KnowledgeArtifact> {
        self.artifacts.iter().find(|artifact| artifact.id == id)
    }

    pub fn by_id_mut(&mut self, id: &str) -> Option<&mut KnowledgeArtifact> {
        self.artifacts.iter_mut().find(|artifact| artifact.id == id)
    }

    pub fn active(&self) -> impl Iterator<Item = &KnowledgeArtifact> {
        self.artifacts
            .iter()
            .filter(|artifact| artifact.state == LifecycleState::Active)
    }
}
