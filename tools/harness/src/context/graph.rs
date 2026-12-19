//! Graphify repository knowledge graph integration.
//!
//! Provides scoped graph queries for symbol discovery, dependency tracing,
//! call relationships, service boundaries, impact analysis, and test mapping
//! without loading the complete graph into the LLM context window.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{HarnessError, Result};

/// Confidence classification of a graph edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EdgeConfidence {
    Extracted,
    Inferred,
    Ambiguous,
}

impl EdgeConfidence {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Extracted => "EXTRACTED",
            Self::Inferred => "INFERRED",
            Self::Ambiguous => "AMBIGUOUS",
        }
    }
}

/// A node within the Graphify repository knowledge graph.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GraphNode {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub file_type: String,
    #[serde(default)]
    pub source_file: Option<String>,
    #[serde(default)]
    pub community: Option<usize>,
    #[serde(default)]
    pub degree: Option<usize>,
}

/// A directed edge in the Graphify repository knowledge graph.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GraphEdge {
    pub source: String,
    pub target: String,
    pub relation: String,
    #[serde(default)]
    pub confidence: Option<String>,
    #[serde(default)]
    pub confidence_score: Option<f64>,
    #[serde(default)]
    pub source_file: Option<String>,
    #[serde(default = "default_weight")]
    pub weight: f64,
}

fn default_weight() -> f64 {
    1.0
}

/// Complete raw schema loaded from `graphify-out/graph.json`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GraphFile {
    #[serde(default)]
    pub nodes: Vec<GraphNode>,
    #[serde(default, alias = "links")]
    pub edges: Vec<GraphEdge>,
    #[serde(default)]
    pub community_labels: BTreeMap<String, String>,
}

/// Scoped query engine over the Graphify knowledge graph.
#[derive(Clone, Debug)]
pub struct KnowledgeGraph {
    pub root: PathBuf,
    pub nodes_by_id: BTreeMap<String, GraphNode>,
    pub outgoing: BTreeMap<String, Vec<GraphEdge>>,
    pub incoming: BTreeMap<String, Vec<GraphEdge>>,
    pub community_labels: BTreeMap<usize, String>,
}

impl KnowledgeGraph {
    /// Load knowledge graph from configured path (e.g. `graphify-out/graph.json`).
    pub fn load(root: &Path, rel_path: &str) -> Result<Self> {
        let full_path = root.join(rel_path);
        if !full_path.is_file() {
            return Err(HarnessError::State(format!(
                "knowledge graph not found at {}; run `just context-index` first",
                full_path.display()
            )));
        }
        let content = fs::read_to_string(&full_path).map_err(|e| {
            HarnessError::Io(std::io::Error::other(format!(
                "failed to read graph file {}: {e}",
                full_path.display()
            )))
        })?;

        let file: GraphFile = serde_json::from_str(&content).map_err(HarnessError::Json)?;
        let mut nodes_by_id = BTreeMap::new();
        for node in file.nodes {
            nodes_by_id.insert(node.id.clone(), node);
        }

        let mut outgoing: BTreeMap<String, Vec<GraphEdge>> = BTreeMap::new();
        let mut incoming: BTreeMap<String, Vec<GraphEdge>> = BTreeMap::new();

        for edge in file.edges {
            outgoing
                .entry(edge.source.clone())
                .or_default()
                .push(edge.clone());
            incoming.entry(edge.target.clone()).or_default().push(edge);
        }

        let mut community_labels = BTreeMap::new();
        for (k, v) in file.community_labels {
            if let Ok(id) = k.parse::<usize>() {
                community_labels.insert(id, v);
            }
        }

        Ok(Self {
            root: root.to_path_buf(),
            nodes_by_id,
            outgoing,
            incoming,
            community_labels,
        })
    }

    /// Load a configured graph when present, preserving errors for unusable files.
    pub fn load_optional(root: &Path, rel_path: &str) -> Result<Option<Self>> {
        let full_path = root.join(rel_path);
        match fs::metadata(&full_path) {
            Ok(metadata) if metadata.is_file() => Self::load(root, rel_path).map(Some),
            Ok(_) => Err(HarnessError::State(format!(
                "knowledge graph path is not a file: {}",
                full_path.display()
            ))),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Total node count.
    pub fn node_count(&self) -> usize {
        self.nodes_by_id.len()
    }

    /// Total edge count.
    pub fn edge_count(&self) -> usize {
        self.outgoing.values().map(|v| v.len()).sum()
    }

    /// Query nodes matching a symbol name or substring.
    pub fn find_symbols(&self, query: &str, limit: usize) -> Vec<GraphNode> {
        let q = query.to_lowercase();
        let mut matches: Vec<_> = self
            .nodes_by_id
            .values()
            .filter(|n| n.id.contains(&q) || n.label.to_lowercase().contains(&q))
            .cloned()
            .collect();

        // Sort exact label matches first, then shorter ids
        matches.sort_by_key(|n| {
            let exact = if n.label.to_lowercase() == q { 0 } else { 1 };
            (exact, n.label.len(), n.id.clone())
        });

        matches.into_iter().take(limit).collect()
    }

    /// Retrieve the immediate neighbors of a node up to `max_depth`.
    pub fn neighbors(&self, start_id: &str, max_depth: usize) -> NeighborResult {
        let mut visited_nodes = BTreeSet::new();
        let mut edges = Vec::new();
        let mut queue = VecDeque::new();

        if let Some(start) = self.nodes_by_id.get(start_id) {
            visited_nodes.insert(start.id.clone());
            queue.push_back((start.id.clone(), 0));
        } else {
            return NeighborResult {
                root: start_id.to_string(),
                nodes: Vec::new(),
                edges: Vec::new(),
            };
        }

        while let Some((curr_id, depth)) = queue.pop_front() {
            if depth >= max_depth {
                continue;
            }

            if let Some(out_edges) = self.outgoing.get(&curr_id) {
                for edge in out_edges {
                    edges.push(edge.clone());
                    if visited_nodes.insert(edge.target.clone()) {
                        queue.push_back((edge.target.clone(), depth + 1));
                    }
                }
            }

            if let Some(in_edges) = self.incoming.get(&curr_id) {
                for edge in in_edges {
                    edges.push(edge.clone());
                    if visited_nodes.insert(edge.source.clone()) {
                        queue.push_back((edge.source.clone(), depth + 1));
                    }
                }
            }
        }

        let nodes = visited_nodes
            .into_iter()
            .filter_map(|id| self.nodes_by_id.get(&id).cloned())
            .collect();

        NeighborResult {
            root: start_id.to_string(),
            nodes,
            edges,
        }
    }

    /// Change Impact Analysis: trace what upstream callers/dependents depend on `target`.
    pub fn impact_analysis(&self, target_pattern: &str, max_depth: usize) -> ImpactReport {
        let candidates = self.find_symbols(target_pattern, 5);
        let mut affected_nodes = BTreeSet::new();
        let mut callers = Vec::new();
        let mut dependent_crates = BTreeSet::new();

        for candidate in &candidates {
            let mut visited = BTreeSet::new();
            let mut queue = VecDeque::new();
            queue.push_back((candidate.id.clone(), 0));
            visited.insert(candidate.id.clone());

            while let Some((curr_id, depth)) = queue.pop_front() {
                if depth >= max_depth {
                    continue;
                }

                if let Some(in_edges) = self.incoming.get(&curr_id) {
                    for edge in in_edges {
                        affected_nodes.insert(edge.source.clone());
                        if let Some(src_node) = self.nodes_by_id.get(&edge.source) {
                            if let Some(src_file) = &src_node.source_file
                                && let Some(crate_name) = extract_crate_from_path(src_file)
                            {
                                dependent_crates.insert(crate_name);
                            }
                            callers.push(ImpactRelation {
                                caller_id: edge.source.clone(),
                                caller_label: src_node.label.clone(),
                                relation: edge.relation.clone(),
                                confidence: edge
                                    .confidence
                                    .clone()
                                    .unwrap_or_else(|| "EXTRACTED".to_string()),
                                target_id: curr_id.clone(),
                            });
                        }
                        if visited.insert(edge.source.clone()) {
                            queue.push_back((edge.source.clone(), depth + 1));
                        }
                    }
                }
            }
        }

        ImpactReport {
            query: target_pattern.to_string(),
            matching_roots: candidates.into_iter().map(|n| n.id).collect(),
            affected_nodes_count: affected_nodes.len(),
            dependent_crates: dependent_crates.into_iter().collect(),
            direct_relations: callers.into_iter().take(25).collect(),
        }
    }

    /// Find related test files or test nodes for a given symbol or crate.
    pub fn find_tests(&self, symbol_query: &str) -> Vec<TestReference> {
        let mut tests = Vec::new();
        let candidates = self.find_symbols(symbol_query, 5);

        for candidate in candidates {
            // Check incoming and outgoing edges for test links
            let edges = self
                .incoming
                .get(&candidate.id)
                .into_iter()
                .flatten()
                .chain(self.outgoing.get(&candidate.id).into_iter().flatten());

            for edge in edges {
                let other_id = if edge.source == candidate.id {
                    &edge.target
                } else {
                    &edge.source
                };

                if let Some(other) = self.nodes_by_id.get(other_id) {
                    let is_test = other.id.contains("test")
                        || other.label.to_lowercase().contains("test")
                        || other
                            .source_file
                            .as_deref()
                            .unwrap_or("")
                            .contains("tests/");

                    if is_test {
                        tests.push(TestReference {
                            test_id: other.id.clone(),
                            test_label: other.label.clone(),
                            source_file: other.source_file.clone().unwrap_or_default(),
                            relation: edge.relation.clone(),
                        });
                    }
                }
            }
        }

        tests.dedup_by(|a, b| a.test_id == b.test_id);
        tests
    }
}

fn extract_crate_from_path(path: &str) -> Option<String> {
    if let Some(idx) = path.find("crates/") {
        let sub = &path[idx + "crates/".len()..];
        if let Some(slash) = sub.find('/') {
            return Some(sub[..slash].to_string());
        }
    } else if let Some(idx) = path.find("apps/") {
        let sub = &path[idx + "apps/".len()..];
        if let Some(slash) = sub.find('/') {
            return Some(format!("app:{}", &sub[..slash]));
        }
    }
    None
}

/// Scoped neighbor query result.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NeighborResult {
    pub root: String,
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
}

/// Relation item in change impact analysis.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ImpactRelation {
    pub caller_id: String,
    pub caller_label: String,
    pub relation: String,
    pub confidence: String,
    pub target_id: String,
}

/// Comprehensive change impact report.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ImpactReport {
    pub query: String,
    pub matching_roots: Vec<String>,
    pub affected_nodes_count: usize,
    pub dependent_crates: Vec<String>,
    pub direct_relations: Vec<ImpactRelation>,
}

/// Reference to a discovered test.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TestReference {
    pub test_id: String,
    pub test_label: String,
    pub source_file: String,
    pub relation: String,
}
