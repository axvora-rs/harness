//! Context Engine configuration models and budget profile definitions.
//!
//! The root configuration and per-subsystem engine settings live in
//! [`engines`](self); loading and path resolution stay here.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{HarnessError, Result};

mod engines;

pub use engines::*;

/// Root configuration for the AXVORA Context Engine.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ContextConfig {
    #[serde(default = "default_schema")]
    pub schema: u32,
    #[serde(default = "default_project")]
    pub project: String,
    #[serde(default)]
    pub engine: EngineConfig,
    #[serde(default)]
    pub context: ContextProfilesSection,
    #[serde(default)]
    pub graph: GraphConfig,
    #[serde(default)]
    pub indexing: IndexingConfig,
    #[serde(default)]
    pub repomap: RepoMapConfig,
    #[serde(default)]
    pub rtk: RtkConfig,
    #[serde(default)]
    pub skills: SkillsConfig,
    #[serde(default)]
    pub memory: MemoryConfig,
    #[serde(default)]
    pub analytics: AnalyticsConfig,
    #[serde(default)]
    pub embeddings: EmbeddingsConfig,
}

fn default_schema() -> u32 {
    1
}

fn default_project() -> String {
    "AXVORA".to_string()
}

impl Default for ContextConfig {
    fn default() -> Self {
        Self {
            schema: default_schema(),
            project: default_project(),
            engine: EngineConfig::default(),
            context: ContextProfilesSection::default(),
            graph: GraphConfig::default(),
            indexing: IndexingConfig::default(),
            repomap: RepoMapConfig::default(),
            rtk: RtkConfig::default(),
            skills: SkillsConfig::default(),
            memory: MemoryConfig::default(),
            analytics: AnalyticsConfig::default(),
            embeddings: EmbeddingsConfig::default(),
        }
    }
}

/// Core engine operational mode settings.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EngineConfig {
    #[serde(default = "default_version")]
    pub version: String,
    /// Target AXVORA application version for version-aware routing.
    #[serde(default)]
    pub axvora_version: Option<String>,
    #[serde(default = "default_true")]
    pub local_first: bool,
    #[serde(default = "default_true")]
    pub deterministic_first: bool,
    #[serde(default)]
    pub allow_remote_llm: bool,
}

fn default_version() -> String {
    "1.0.0".to_string()
}

pub(super) fn default_true() -> bool {
    true
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            version: default_version(),
            axvora_version: None,
            local_first: true,
            deterministic_first: true,
            allow_remote_llm: false,
        }
    }
}

/// Context profiles collection.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ContextProfilesSection {
    #[serde(default)]
    pub profiles: BTreeMap<String, ContextProfile>,
}

impl Default for ContextProfilesSection {
    fn default() -> Self {
        let mut profiles = BTreeMap::new();
        profiles.insert(
            "minimal".to_string(),
            ContextProfile {
                retrieval_tokens: 2000,
                source_tokens: 1200,
                docs_tokens: 500,
                skill_tokens: 300,
                map_lod: 1,
            },
        );
        profiles.insert(
            "balanced".to_string(),
            ContextProfile {
                retrieval_tokens: 8000,
                source_tokens: 4500,
                docs_tokens: 2000,
                skill_tokens: 1000,
                map_lod: 2,
            },
        );
        profiles.insert(
            "deep".to_string(),
            ContextProfile {
                retrieval_tokens: 16000,
                source_tokens: 10000,
                docs_tokens: 3500,
                skill_tokens: 1500,
                map_lod: 3,
            },
        );
        profiles.insert(
            "security_review".to_string(),
            ContextProfile {
                retrieval_tokens: 12000,
                source_tokens: 7000,
                docs_tokens: 3000,
                skill_tokens: 1200,
                map_lod: 2,
            },
        );
        profiles.insert(
            "architecture_review".to_string(),
            ContextProfile {
                retrieval_tokens: 12000,
                source_tokens: 6000,
                docs_tokens: 4500,
                skill_tokens: 1000,
                map_lod: 2,
            },
        );
        profiles.insert(
            "recovery".to_string(),
            ContextProfile {
                retrieval_tokens: 4000,
                source_tokens: 2000,
                docs_tokens: 1000,
                skill_tokens: 500,
                map_lod: 1,
            },
        );
        Self { profiles }
    }
}

/// Token budget allocation for a single context profile.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct ContextProfile {
    pub retrieval_tokens: usize,
    pub source_tokens: usize,
    pub docs_tokens: usize,
    pub skill_tokens: usize,
    pub map_lod: u8,
}

/// Load configuration from `.harness/context/config.toml` relative to the repository root.
pub fn load_config(root: &Path) -> Result<ContextConfig> {
    let path = config_path(root);
    if !path.is_file() {
        return Ok(ContextConfig::default());
    }
    let text = fs::read_to_string(&path)
        .map_err(|e| HarnessError::Config(format!("failed to read {}: {e}", path.display())))?;
    toml::from_str(&text)
        .map_err(|e| HarnessError::Config(format!("invalid {}: {e}", path.display())))
}

/// Path to the context configuration file.
pub fn config_path(root: &Path) -> PathBuf {
    root.join(".harness/context/config.toml")
}
