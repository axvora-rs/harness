use serde::{Deserialize, Serialize};

use crate::error::{HarnessError, Result};

use super::default_true;
fn default_max_experiences() -> usize {
    200
}
fn default_max_artifacts() -> usize {
    200
}
fn default_retention_days() -> u64 {
    180
}
fn default_stale_after_days() -> u64 {
    30
}
fn default_archive_after_days() -> u64 {
    90
}
fn default_duplicate_threshold_percent() -> u8 {
    80
}
fn default_retrieval_max_results() -> usize {
    5
}
fn default_retrieval_max_tokens() -> usize {
    1200
}
fn default_skills_dir() -> String {
    ".agents/skills".to_owned()
}
fn default_curator_max_history() -> usize {
    20
}
fn default_reflection_max_candidates() -> usize {
    4
}

/// Continuous-learning configuration. Learning is deterministic and local:
/// semantic reflection is delegated to the existing coding agent as a
/// structured contract, never to a bundled model provider.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct LearningConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub observe_on_verified_task: bool,
    #[serde(default = "default_true")]
    pub observe_on_error_resolution: bool,
    /// Deterministic candidate extraction after observation. Agent-assisted
    /// reflection is never automatic.
    #[serde(default = "default_true")]
    pub auto_extract_candidates: bool,
    /// Validate deterministically extracted candidates against evidence.
    /// Approval is never automatic.
    #[serde(default = "default_true")]
    pub auto_validate_candidates: bool,
    /// Run the deterministic curator when a session hands off.
    #[serde(default = "default_true")]
    pub curate_on_handoff: bool,
    /// Include bounded learned knowledge in assembled task context.
    #[serde(default = "default_true")]
    pub context_injection: bool,
    #[serde(default = "default_max_experiences")]
    pub max_experiences: usize,
    #[serde(default = "default_max_artifacts")]
    pub max_artifacts: usize,
    #[serde(default = "default_retention_days")]
    pub retention_days: u64,
    #[serde(default = "default_stale_after_days")]
    pub stale_after_days: u64,
    #[serde(default = "default_archive_after_days")]
    pub archive_after_days: u64,
    #[serde(default = "default_duplicate_threshold_percent")]
    pub duplicate_threshold_percent: u8,
    #[serde(default = "default_retrieval_max_results")]
    pub retrieval_max_results: usize,
    #[serde(default = "default_retrieval_max_tokens")]
    pub retrieval_max_tokens: usize,
    #[serde(default = "default_skills_dir")]
    pub skills_dir: String,
    #[serde(default = "default_curator_max_history")]
    pub curator_max_history: usize,
    #[serde(default = "default_reflection_max_candidates")]
    pub reflection_max_candidates: usize,
}

impl Default for LearningConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            observe_on_verified_task: true,
            observe_on_error_resolution: true,
            auto_extract_candidates: true,
            auto_validate_candidates: true,
            curate_on_handoff: true,
            context_injection: true,
            max_experiences: default_max_experiences(),
            max_artifacts: default_max_artifacts(),
            retention_days: default_retention_days(),
            stale_after_days: default_stale_after_days(),
            archive_after_days: default_archive_after_days(),
            duplicate_threshold_percent: default_duplicate_threshold_percent(),
            retrieval_max_results: default_retrieval_max_results(),
            retrieval_max_tokens: default_retrieval_max_tokens(),
            skills_dir: default_skills_dir(),
            curator_max_history: default_curator_max_history(),
            reflection_max_candidates: default_reflection_max_candidates(),
        }
    }
}

impl LearningConfig {
    /// Reject configurations that would disable bounds or invert the
    /// lifecycle windows.
    pub fn validate(&self) -> Result<()> {
        if self.max_experiences == 0 || self.max_artifacts == 0 {
            return Err(HarnessError::Config(
                "learning caps must be greater than zero".to_owned(),
            ));
        }
        if self.retrieval_max_results == 0 || self.retrieval_max_tokens == 0 {
            return Err(HarnessError::Config(
                "learning retrieval limits must be greater than zero".to_owned(),
            ));
        }
        if self.stale_after_days == 0
            || self.archive_after_days <= self.stale_after_days
            || self.retention_days <= self.archive_after_days
        {
            return Err(HarnessError::Config(
                "learning windows must satisfy 0 < stale < archive < retention".to_owned(),
            ));
        }
        if self.duplicate_threshold_percent == 0 || self.duplicate_threshold_percent > 100 {
            return Err(HarnessError::Config(
                "learning duplicate threshold must be within 1..=100".to_owned(),
            ));
        }
        if self.curator_max_history == 0 || self.reflection_max_candidates == 0 {
            return Err(HarnessError::Config(
                "learning history and reflection limits must be greater than zero".to_owned(),
            ));
        }
        Ok(())
    }

    /// Duplicate similarity threshold as a ratio.
    pub fn duplicate_threshold(&self) -> f32 {
        f32::from(self.duplicate_threshold_percent) / 100.0
    }

    /// Skill directory relative to the project root, rejecting escapes.
    pub fn skills_dir(&self) -> Result<std::path::PathBuf> {
        let path = std::path::Path::new(&self.skills_dir);
        if path.is_absolute()
            || path
                .components()
                .any(|part| matches!(part, std::path::Component::ParentDir))
        {
            return Err(HarnessError::Config(
                "learning.skills_dir must be a relative path without '..'".to_owned(),
            ));
        }
        Ok(path.to_path_buf())
    }
}
