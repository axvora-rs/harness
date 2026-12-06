//! Hybrid context retrieval engine with Reciprocal Rank Fusion (RRF).
//!
//! Combines exact symbol matching, full-text documentation search, knowledge
//! graph traversal, and git-diff relevance into a single ranked result set.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::doc_index::DocIndex;
use super::graph::KnowledgeGraph;
use super::semantic::SemanticIndex;

/// A single ranked search result from hybrid retrieval.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HybridResult {
    pub id: String,
    pub title: String,
    pub source: String,
    pub line_range: Option<(usize, usize)>,
    pub category: String,
    pub rrf_score: f64,
    pub snippet: String,
}

/// Hybrid search engine combining semantic code symbols, docs, and knowledge graph.
pub struct HybridRetriever<'a> {
    pub semantic: Option<&'a SemanticIndex>,
    pub doc_index: Option<&'a DocIndex>,
    pub graph: Option<&'a KnowledgeGraph>,
    pub dirty_files: Option<&'a [String]>,
}

impl<'a> HybridRetriever<'a> {
    pub fn new(
        semantic: Option<&'a SemanticIndex>,
        doc_index: Option<&'a DocIndex>,
        graph: Option<&'a KnowledgeGraph>,
        dirty_files: Option<&'a [String]>,
    ) -> Self {
        Self {
            semantic,
            doc_index,
            graph,
            dirty_files,
        }
    }

    /// Execute hybrid search across all available indexes and combine with Reciprocal Rank Fusion.
    pub fn query(&self, query_str: &str, limit: usize) -> Vec<HybridResult> {
        let k = 60.0; // standard RRF constant
        let mut rrf_scores: BTreeMap<String, (f64, HybridResult)> = BTreeMap::new();

        // 1. Semantic symbol search
        if let Some(semantic) = self.semantic {
            let sym_matches = semantic.search(query_str, 20);
            for (rank, sym) in sym_matches.into_iter().enumerate() {
                let key = format!("sym:{}:{}", sym.file_path, sym.name);
                let score = 1.0 / (k + (rank + 1) as f64);
                let res = HybridResult {
                    id: key.clone(),
                    title: sym.name.clone(),
                    source: sym.file_path.clone(),
                    line_range: Some((sym.line_start, sym.line_end)),
                    category: format!("code_{}", sym.kind.as_str()),
                    rrf_score: score,
                    snippet: sym.signature.clone(),
                };
                let entry = rrf_scores.entry(key).or_insert((0.0, res));
                entry.0 += score;
                entry.1.rrf_score = entry.0;
            }
        }

        // 2. Documentation search
        if let Some(doc_idx) = self.doc_index {
            let doc_matches = doc_idx.search(query_str, 20);
            for (rank, dm) in doc_matches.into_iter().enumerate() {
                let key = format!("doc:{}:{}", dm.file_path, dm.heading);
                let score = 1.0 / (k + (rank + 1) as f64);
                let res = HybridResult {
                    id: key.clone(),
                    title: dm.heading.clone(),
                    source: dm.file_path.clone(),
                    line_range: Some((dm.line_start, dm.line_end)),
                    category: "documentation".to_string(),
                    rrf_score: score,
                    snippet: dm.excerpt,
                };
                let entry = rrf_scores.entry(key).or_insert((0.0, res));
                entry.0 += score;
                entry.1.rrf_score = entry.0;
            }
        }

        // 3. Knowledge graph symbol matches
        if let Some(graph) = self.graph {
            let graph_matches = graph.find_symbols(query_str, 20);
            for (rank, node) in graph_matches.into_iter().enumerate() {
                let key = format!("graph:{}", node.id);
                let score = (1.0 / (k + (rank + 1) as f64)) * 0.85;
                let src_file = node.source_file.clone().unwrap_or_default();
                let res = HybridResult {
                    id: key.clone(),
                    title: node.label.clone(),
                    source: src_file,
                    line_range: None,
                    category: format!("graph_{}", node.file_type),
                    rrf_score: score,
                    snippet: format!(
                        "Graph entity: {} (deg {})",
                        node.label,
                        node.degree.unwrap_or(0)
                    ),
                };
                let entry = rrf_scores.entry(key).or_insert((0.0, res));
                entry.0 += score;
                entry.1.rrf_score = entry.0;
            }
        }

        // 4. Boost items related to dirty git working tree files
        if let Some(dirty) = self.dirty_files {
            for dirty_file in dirty {
                for entry in rrf_scores.values_mut() {
                    if entry.1.source.contains(dirty_file) {
                        entry.0 += 0.05; // Git change relevance boost
                        entry.1.rrf_score = entry.0;
                    }
                }
            }
        }

        let mut sorted: Vec<_> = rrf_scores.into_values().map(|(_, item)| item).collect();
        sorted.sort_by(|a, b| {
            b.rrf_score
                .partial_cmp(&a.rrf_score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        sorted.into_iter().take(limit).collect()
    }
}
