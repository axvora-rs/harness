//! Context Engine configuration models and budget profile definitions.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{HarnessError, Result};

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
        }
    }
}

/// Core engine operational mode settings.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EngineConfig {
    #[serde(default = "default_version")]
    pub version: String,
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

fn default_true() -> bool {
    true
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            version: default_version(),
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

/// Knowledge graph provider configuration.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GraphConfig {
    #[serde(default = "default_graph_provider")]
    pub provider: String,
    #[serde(default = "default_graph_path")]
    pub graph_path: String,
    #[serde(default)]
    pub allow_model_inference: bool,
    #[serde(default = "default_max_subgraph_nodes")]
    pub max_subgraph_nodes: usize,
    #[serde(default = "default_max_subgraph_edges")]
    pub max_subgraph_edges: usize,
    #[serde(default = "default_true")]
    pub provenance_required: bool,
}

fn default_graph_provider() -> String {
    "graphify".to_string()
}

fn default_graph_path() -> String {
    "graphify-out/graph.json".to_string()
}

fn default_max_subgraph_nodes() -> usize {
    40
}

fn default_max_subgraph_edges() -> usize {
    80
}

impl Default for GraphConfig {
    fn default() -> Self {
        Self {
            provider: default_graph_provider(),
            graph_path: default_graph_path(),
            allow_model_inference: false,
            max_subgraph_nodes: default_max_subgraph_nodes(),
            max_subgraph_edges: default_max_subgraph_edges(),
            provenance_required: true,
        }
    }
}

/// Incremental indexing and freshness rules.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IndexingConfig {
    #[serde(default = "default_index_dir")]
    pub index_dir: String,
    #[serde(default = "default_cache_dir")]
    pub cache_dir: String,
    #[serde(default = "default_true")]
    pub incremental: bool,
    #[serde(default = "default_hash_algorithm")]
    pub hash_algorithm: String,
    #[serde(default = "default_true")]
    pub use_git_diff: bool,
    #[serde(default = "default_stale_secs")]
    pub stale_threshold_secs: u64,
    #[serde(default = "default_excludes")]
    pub excludes: Vec<String>,
}

fn default_index_dir() -> String {
    ".harness/context/index".to_string()
}

fn default_cache_dir() -> String {
    ".harness/context/cache".to_string()
}

fn default_hash_algorithm() -> String {
    "sha256".to_string()
}

fn default_stale_secs() -> u64 {
    86400
}

fn default_excludes() -> Vec<String> {
    vec![
        "target/**".to_string(),
        ".git/**".to_string(),
        ".harness/evidence/**".to_string(),
        "graphify-out/**".to_string(),
        "*.lock".to_string(),
        "assets/branding/*.png".to_string(),
        "assets/branding/*.svg".to_string(),
    ]
}

impl Default for IndexingConfig {
    fn default() -> Self {
        Self {
            index_dir: default_index_dir(),
            cache_dir: default_cache_dir(),
            incremental: true,
            hash_algorithm: default_hash_algorithm(),
            use_git_diff: true,
            stale_threshold_secs: default_stale_secs(),
            excludes: default_excludes(),
        }
    }
}

/// Aider-style token-budgeted Repository Map configuration.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RepoMapConfig {
    #[serde(default = "default_maps_dir")]
    pub maps_dir: String,
    #[serde(default = "default_pagerank_damping")]
    pub pagerank_damping: f64,
    #[serde(default = "default_lod")]
    pub default_lod: u8,
    #[serde(default)]
    pub budgets: RepoMapBudgets,
}

fn default_maps_dir() -> String {
    ".harness/context/maps".to_string()
}

fn default_pagerank_damping() -> f64 {
    0.85
}

fn default_lod() -> u8 {
    2
}

impl Default for RepoMapConfig {
    fn default() -> Self {
        Self {
            maps_dir: default_maps_dir(),
            pagerank_damping: default_pagerank_damping(),
            default_lod: default_lod(),
            budgets: RepoMapBudgets::default(),
        }
    }
}

/// Token limits per Level of Detail for RepoMap.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct RepoMapBudgets {
    #[serde(default = "default_lod_0")]
    pub lod_0_tokens: usize,
    #[serde(default = "default_lod_1")]
    pub lod_1_tokens: usize,
    #[serde(default = "default_lod_2")]
    pub lod_2_tokens: usize,
    #[serde(default = "default_lod_3")]
    pub lod_3_tokens: usize,
}

fn default_lod_0() -> usize {
    600
}

fn default_lod_1() -> usize {
    1800
}

fn default_lod_2() -> usize {
    4500
}

fn default_lod_3() -> usize {
    9000
}

impl Default for RepoMapBudgets {
    fn default() -> Self {
        Self {
            lod_0_tokens: default_lod_0(),
            lod_1_tokens: default_lod_1(),
            lod_2_tokens: default_lod_2(),
            lod_3_tokens: default_lod_3(),
        }
    }
}

/// RTK (Rust Token Killer) output proxy configuration.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RtkConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_rtk_path")]
    pub command_path: String,
    #[serde(default = "default_raw_evidence_dir")]
    pub raw_evidence_dir: String,
    #[serde(default = "default_true")]
    pub compress_cargo: bool,
    #[serde(default = "default_true")]
    pub compress_git: bool,
    #[serde(default = "default_true")]
    pub compress_test: bool,
    #[serde(default = "default_true")]
    pub compress_docker: bool,
    #[serde(default = "default_true")]
    pub preserve_errors: bool,
    #[serde(default = "default_true")]
    pub preserve_stack_traces: bool,
}

fn default_rtk_path() -> String {
    "rtk".to_string()
}

fn default_raw_evidence_dir() -> String {
    ".harness/evidence/raw_commands".to_string()
}

impl Default for RtkConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            command_path: default_rtk_path(),
            raw_evidence_dir: default_raw_evidence_dir(),
            compress_cargo: true,
            compress_git: true,
            compress_test: true,
            compress_docker: true,
            preserve_errors: true,
            preserve_stack_traces: true,
        }
    }
}

/// Progressive skill disclosure settings.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SkillsConfig {
    #[serde(default = "default_true")]
    pub progressive_disclosure: bool,
    #[serde(default = "default_max_active_skills")]
    pub max_active_skills: usize,
    #[serde(default = "default_skills_dir")]
    pub skills_dir: String,
}

fn default_max_active_skills() -> usize {
    3
}

fn default_skills_dir() -> String {
    ".agents/skills".to_string()
}

impl Default for SkillsConfig {
    fn default() -> Self {
        Self {
            progressive_disclosure: true,
            max_active_skills: default_max_active_skills(),
            skills_dir: default_skills_dir(),
        }
    }
}

/// Persistent memory and compaction configuration.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemoryConfig {
    #[serde(default = "default_memory_dir")]
    pub memory_dir: String,
    #[serde(default = "default_retention_days")]
    pub retention_days: u32,
    #[serde(default = "default_max_entries")]
    pub max_entries_per_scope: usize,
    #[serde(default = "default_true")]
    pub auto_compact_on_handoff: bool,
}

fn default_memory_dir() -> String {
    ".harness/context/memory".to_string()
}

fn default_retention_days() -> u32 {
    90
}

fn default_max_entries() -> usize {
    100
}

impl Default for MemoryConfig {
    fn default() -> Self {
        Self {
            memory_dir: default_memory_dir(),
            retention_days: default_retention_days(),
            max_entries_per_scope: default_max_entries(),
            auto_compact_on_handoff: true,
        }
    }
}

/// Token usage analytics and reporting.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AnalyticsConfig {
    #[serde(default = "default_metrics_dir")]
    pub metrics_dir: String,
    #[serde(default = "default_true")]
    pub track_token_usage: bool,
    #[serde(default = "default_true")]
    pub record_per_task: bool,
}

fn default_metrics_dir() -> String {
    ".harness/context/metrics".to_string()
}

impl Default for AnalyticsConfig {
    fn default() -> Self {
        Self {
            metrics_dir: default_metrics_dir(),
            track_token_usage: true,
            record_per_task: true,
        }
    }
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
