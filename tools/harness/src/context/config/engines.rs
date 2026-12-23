//! Per-subsystem Context Engine settings: graph, indexing, repo map, RTK,
//! skills, memory, and analytics.

use serde::{Deserialize, Serialize};

use super::default_true;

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

/// Optional embedding-based semantic reranking.
///
/// Disabled by default: the deterministic lexical indexes stay the only
/// dependency of a default build. `weight` is the semantic share of the
/// normalized fusion; a disjoint tuning/evaluation split over the harness
/// source (5+5 labeled queries) favored 1.0 on both splits, so the default is
/// the measured optimum rather than an assumed value.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EmbeddingsConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_embedding_model")]
    pub model: String,
    #[serde(default = "default_embedding_weight")]
    pub weight: f64,
    #[serde(default = "default_embedding_max_chars")]
    pub max_chars: usize,
}

fn default_embedding_model() -> String {
    "qwen3-embedding:4b".to_string()
}

fn default_embedding_weight() -> f64 {
    1.0
}

fn default_embedding_max_chars() -> usize {
    2000
}

impl Default for EmbeddingsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            model: default_embedding_model(),
            weight: default_embedding_weight(),
            max_chars: default_embedding_max_chars(),
        }
    }
}
