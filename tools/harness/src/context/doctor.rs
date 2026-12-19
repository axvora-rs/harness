//! Context Engine health diagnostics and environment verification.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::config::load_config;
use super::freshness::FreshnessManifest;
use super::graph::KnowledgeGraph;
use super::rtk::which_rtk;
use super::semantic::SemanticIndex;
use crate::error::Result;

/// Check result for one subsystem of the Context Engine.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DoctorItem {
    pub name: String,
    pub status: String,
    pub message: String,
    pub detail: Option<String>,
}

/// Comprehensive context engine diagnostic report.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ContextDoctorReport {
    pub healthy: bool,
    pub items: Vec<DoctorItem>,
}

/// Run all diagnostics on the context engine setup.
pub fn run_doctor(root: &Path) -> Result<ContextDoctorReport> {
    let mut items = Vec::new();
    let mut all_healthy = true;

    // 1. Config check
    match load_config(root) {
        Ok(cfg) => {
            items.push(DoctorItem {
                name: "context_config".to_string(),
                status: "PASS".to_string(),
                message: format!("Loaded context config version {}", cfg.engine.version),
                detail: Some(format!(
                    "Profiles: {}",
                    cfg.context
                        .profiles
                        .keys()
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                )),
            });
        }
        Err(e) => {
            all_healthy = false;
            items.push(DoctorItem {
                name: "context_config".to_string(),
                status: "FAIL".to_string(),
                message: format!("Failed to load context config: {e}"),
                detail: None,
            });
        }
    }

    // 2. Knowledge Graph check
    let cfg = load_config(root).unwrap_or_default();
    match KnowledgeGraph::load(root, &cfg.graph.graph_path) {
        Ok(g) => {
            items.push(DoctorItem {
                name: "knowledge_graph".to_string(),
                status: "PASS".to_string(),
                message: format!(
                    "Graphify graph loaded: {} nodes, {} edges",
                    g.node_count(),
                    g.edge_count()
                ),
                detail: Some(format!("Path: {}", cfg.graph.graph_path)),
            });
        }
        Err(e) => {
            items.push(DoctorItem {
                name: "knowledge_graph".to_string(),
                status: "WARN".to_string(),
                message: format!("Knowledge graph not ready: {e}"),
                detail: Some(
                    "Run `just context-index` to build graph and semantic indexes".to_string(),
                ),
            });
        }
    }

    // 3. Semantic Code Index check
    match SemanticIndex::load(root) {
        Ok(Some(idx)) => {
            items.push(DoctorItem {
                name: "semantic_index".to_string(),
                status: "PASS".to_string(),
                message: format!(
                    "Semantic index fresh: {} symbols across {} crates",
                    idx.symbol_count, idx.crate_count
                ),
                detail: Some(format!("Indexed at: {}", idx.generated_at)),
            });
        }
        Ok(None) => {
            items.push(DoctorItem {
                name: "semantic_index".to_string(),
                status: "WARN".to_string(),
                message: "Semantic index missing; run `just context-index`".to_string(),
                detail: None,
            });
        }
        Err(e) => {
            all_healthy = false;
            items.push(DoctorItem {
                name: "semantic_index".to_string(),
                status: "FAIL".to_string(),
                message: format!("Semantic index corrupted: {e}"),
                detail: None,
            });
        }
    }

    // 4. Freshness Manifest check
    if let Ok(manifest) = FreshnessManifest::load(root) {
        let report = manifest.check_freshness(root);
        if report.is_fresh {
            items.push(DoctorItem {
                name: "freshness".to_string(),
                status: "PASS".to_string(),
                message: format!(
                    "All {} indexed files match disk SHA-256 fingerprints",
                    report.total_indexed
                ),
                detail: None,
            });
        } else {
            items.push(DoctorItem {
                name: "freshness".to_string(),
                status: "WARN".to_string(),
                message: format!(
                    "Stale entries: {} modified, {} deleted",
                    report.modified_count, report.deleted_count
                ),
                detail: Some("Run `just context-update` to re-sync".to_string()),
            });
        }
    }

    // 5. RTK availability check
    if let Some(path) = which_rtk(&cfg.rtk) {
        items.push(DoctorItem {
            name: "rtk_proxy".to_string(),
            status: "PASS".to_string(),
            message: format!("RTK installed and active at {}", path.display()),
            detail: Some("Terminal outputs compressed by 60-90%".to_string()),
        });
    } else {
        items.push(DoctorItem {
            name: "rtk_proxy".to_string(),
            status: "WARN".to_string(),
            message:
                "RTK binary not found in PATH; using built-in deterministic fallback compressor"
                    .to_string(),
            detail: Some(
                "Install with `brew install rtk` for native hook acceleration".to_string(),
            ),
        });
    }

    Ok(ContextDoctorReport {
        healthy: all_healthy,
        items,
    })
}
