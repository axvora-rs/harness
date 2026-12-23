//! AXVORA AI Context Engineering, Token Optimization & Agentic Intelligence Engine.
//!
//! Provides progressive disclosure, Aider-style token-budgeted repository maps,
//! Graphify knowledge graph queries, Rust semantic indexing, incremental freshness
//! checks, RTK output optimization, and persistent memory compaction.

pub mod analytics;
pub mod benchmark;
pub mod budget;
pub mod config;
pub mod doc_index;
pub mod doctor;
pub mod embedding;
pub mod freshness;
pub mod graph;
pub mod memory;
pub mod repomap;
pub mod retrieval;
pub mod rtk;
pub mod semantic;
pub mod skills;
pub mod task_context;
pub mod text;

use std::fs;
use std::path::Path;

pub use analytics::{UsageAnalytics, UsageEvent};
pub use benchmark::{ContextBenchmarkReport, run_benchmarks};
pub use budget::{BudgetCategory, BudgetTracker, estimate_tokens};
pub use config::{
    ContextConfig, ContextConfigFile, ContextProfile, RepoMapBudgets, load_config, load_config_file,
};
pub use doc_index::{DocIndex, DocMatch, build_doc_index};
pub use doctor::{ContextDoctorReport, run_doctor};
pub use embedding::{
    Embedder, EmbeddingIndex, build_embedding_index, embed_query, embedding_sources,
    local_embedder, update_embedding_index,
};
pub use freshness::{FreshnessManifest, FreshnessReport, detect_dirty_files, update_manifest};
pub use graph::{ImpactReport, KnowledgeGraph, NeighborResult};
pub use memory::{MemoryEntry, MemoryScope, MemoryStore, compact_session};
pub use repomap::{RepoMap, generate_map};
pub use retrieval::{HybridResult, HybridRetriever};
pub use rtk::{CommandOptimizationReport, execute_optimized, which_rtk};
pub use semantic::{SemanticIndex, SemanticSymbol, SymbolKind, build_semantic_index};
pub use skills::{SkillCatalog, SkillMetadata};
pub use task_context::{
    TaskContextDetails, TaskContextPackage, assemble_task_context, assemble_task_context_detailed,
};

use crate::error::{HarnessError, Result};
use crate::model::Requirement;
use crate::store::Harness;

/// Backward-compatible task context renderer for existing harness commands.
pub fn render(h: &Harness, task_id: Option<&str>) -> Result<String> {
    let pkg = assemble_task_context(h, task_id, Some("balanced"))?;
    Ok(pkg.content)
}

/// Backward-compatible skill routing function.
pub fn route(skills: &crate::model::SkillLock, requirement: &Requirement) -> Vec<String> {
    let mut routed = std::collections::BTreeSet::new();
    for tag in &requirement.tags {
        for rule in skills.routes.iter().filter(|rule| &rule.tag == tag) {
            for skill in &rule.skills {
                routed.insert(skill.clone());
            }
        }
    }
    routed.into_iter().collect()
}

/// Initialize context engine state and directories.
pub fn init(root: &Path) -> Result<String> {
    for dir in ["index", "cache", "maps", "memory", "evaluations", "metrics"] {
        fs::create_dir_all(root.join(".harness/context").join(dir))?;
    }
    let cfg_path = root.join(".harness/context/config.toml");
    if !cfg_path.is_file() {
        let default_cfg = toml::to_string_pretty(&ContextConfig::default()).map_err(|e| {
            HarnessError::Config(format!("failed to serialize default config: {e}"))
        })?;
        fs::write(&cfg_path, default_cfg)?;
    }
    Ok("Context Engine directories and default config initialized.".to_string())
}

/// Run full semantic and documentation indexing.
pub fn index_all(root: &Path) -> Result<IndexSummary> {
    let semantic = build_semantic_index(root)?;
    let doc_idx = build_doc_index(root)?;

    let mut indexed_paths = Vec::new();
    for sym in &semantic.symbols {
        indexed_paths.push(sym.file_path.clone());
    }
    for sec in &doc_idx.sections {
        indexed_paths.push(sec.file_path.clone());
    }
    indexed_paths.sort();
    indexed_paths.dedup();

    let manifest = update_manifest(root, &indexed_paths)?;

    Ok(IndexSummary {
        crates_indexed: semantic.crate_count,
        symbols_indexed: semantic.symbol_count,
        documents_indexed: doc_idx.document_count,
        sections_indexed: doc_idx.section_count,
        total_files_fingerprinted: manifest.entries.len(),
    })
}

/// Refresh indexes incrementally using git diff and content hashes.
pub fn update_incremental(root: &Path) -> Result<UpdateSummary> {
    let dirty = detect_dirty_files(root);
    let manifest = FreshnessManifest::load(root)?;
    let freshness = manifest.check_freshness(root);

    let needs_reindex = !dirty.is_empty() || !freshness.is_fresh;

    if needs_reindex {
        let index_res = index_all(root)?;
        Ok(UpdateSummary {
            was_incremental: true,
            dirty_files_count: dirty.len(),
            modified_files_count: freshness.modified_count,
            deleted_files_count: freshness.deleted_count,
            reindexed: true,
            total_symbols: index_res.symbols_indexed,
        })
    } else {
        Ok(UpdateSummary {
            was_incremental: true,
            dirty_files_count: 0,
            modified_files_count: 0,
            deleted_files_count: 0,
            reindexed: false,
            total_symbols: manifest.entries.len(),
        })
    }
}

/// Get high-level context engine status report.
pub fn status(root: &Path) -> Result<ContextStatusReport> {
    let cfg = load_config(root)?;
    let manifest = FreshnessManifest::load(root).unwrap_or_default();
    let freshness = manifest.check_freshness(root);
    let semantic = SemanticIndex::load(root)?;
    let doc_idx = DocIndex::load(root)?;
    let graph = KnowledgeGraph::load_optional(root, &cfg.graph.graph_path)?;
    let rtk_active = which_rtk(&cfg.rtk).is_some();

    Ok(ContextStatusReport {
        version: cfg.engine.version,
        is_fresh: freshness.is_fresh,
        indexed_files: manifest.entries.len(),
        modified_files: freshness.modified_count,
        crates_count: semantic.as_ref().map(|s| s.crate_count).unwrap_or(0),
        symbols_count: semantic.as_ref().map(|s| s.symbol_count).unwrap_or(0),
        doc_sections: doc_idx.as_ref().map(|d| d.section_count).unwrap_or(0),
        graph_nodes: graph.as_ref().map(|g| g.node_count()).unwrap_or(0),
        graph_edges: graph.as_ref().map(|g| g.edge_count()).unwrap_or(0),
        rtk_enabled: cfg.rtk.enabled,
        rtk_active,
    })
}

/// Summary of an indexing run.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct IndexSummary {
    pub crates_indexed: usize,
    pub symbols_indexed: usize,
    pub documents_indexed: usize,
    pub sections_indexed: usize,
    pub total_files_fingerprinted: usize,
}

/// Summary of an incremental update.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct UpdateSummary {
    pub was_incremental: bool,
    pub dirty_files_count: usize,
    pub modified_files_count: usize,
    pub deleted_files_count: usize,
    pub reindexed: bool,
    pub total_symbols: usize,
}

/// Status report for `just context-status`.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ContextStatusReport {
    pub version: String,
    pub is_fresh: bool,
    pub indexed_files: usize,
    pub modified_files: usize,
    pub crates_count: usize,
    pub symbols_count: usize,
    pub doc_sections: usize,
    pub graph_nodes: usize,
    pub graph_edges: usize,
    pub rtk_enabled: bool,
    pub rtk_active: bool,
}
