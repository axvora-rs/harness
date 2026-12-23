//! Hybrid context retrieval using Reciprocal Rank Fusion (RRF).
//!
//! Code, documentation, and graph hits share a score only when their
//! file and label identify a unique item in both indexes.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::doc_index::DocIndex;
use super::embedding::{EmbeddingIndex, EmbeddingKey, ranked_hits};
use super::graph::KnowledgeGraph;
use super::semantic::{SemanticIndex, SymbolKind};

const RRF_K: f64 = 60.0;
const GRAPH_WEIGHT: f64 = 0.85;
const DIRTY_FILE_BOOST: f64 = 0.005;
/// Maximum embedding candidates added per query.
const EMBEDDING_CANDIDATES: usize = 20;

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

/// Hybrid search engine combining semantic code symbols, docs, and the graph.
pub struct HybridRetriever<'a> {
    pub semantic: Option<&'a SemanticIndex>,
    pub doc_index: Option<&'a DocIndex>,
    pub graph: Option<&'a KnowledgeGraph>,
    pub dirty_files: Option<&'a [String]>,
}

/// Hybrid retriever with optional embedding rerank (0.2.1+).
pub struct EmbeddingHybridRetriever<'a> {
    pub base: HybridRetriever<'a>,
    embedding: Option<&'a EmbeddingIndex>,
    embedding_query: Option<&'a [f32]>,
    embedding_weight: f64,
}

// Include line numbers so repeated names in the same file remain distinct.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ResultKey {
    Symbol(String, String, usize),
    Document(String, String, usize),
    Graph(String),
    Embedding(String),
}

type LabelCounts<'a> = BTreeMap<(&'a str, &'a str), usize>;
struct Candidate {
    key: ResultKey,
    callable: bool,
}
type Candidates = BTreeMap<(String, String, String), Candidate>;

// Count only labels among the search hits, while checking the entire index
// for ambiguity. The temporary maps stay bounded by the number of hits.
fn label_counts<'a>(
    items: impl Iterator<Item = (&'a str, &'a str)>,
    targets: impl Iterator<Item = (&'a str, &'a str)>,
) -> LabelCounts<'a> {
    let targets: BTreeSet<_> = targets.collect();
    let mut counts = BTreeMap::new();
    for pair in items {
        if targets.contains(&pair) {
            *counts.entry(pair).or_default() += 1;
        }
    }
    counts
}

// Graphify labels Rust functions as "name()" and methods as ".name()".
// Keep other labels literal, and only match normalized labels to callable
// Rust symbols. This deliberately does not attempt to parse arbitrary labels.
fn graph_label<'a>(file_type: &str, label: &'a str) -> (&'a str, bool) {
    if file_type == "code"
        && let Some(name) = label.strip_suffix("()")
    {
        let name = name.strip_prefix('.').unwrap_or(name);
        let mut bytes = name.bytes();
        if bytes
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
            && bytes.all(|c| c.is_ascii_alphanumeric() || c == b'_')
        {
            return (name, true);
        }
    }
    (label, false)
}

pub(crate) fn score(rank: usize, weight: f64) -> f64 {
    weight / (RRF_K + (rank + 1) as f64)
}

/// Add embedding hits the lexical retrievers missed, and boost the ones they
/// found, so semantic matches can enter the candidate union before blending.
fn add_embedding_candidates(
    results: &mut BTreeMap<ResultKey, HybridResult>,
    scores: &BTreeMap<EmbeddingKey, f64>,
    weight: f64,
) {
    for (rank, (key, _)) in ranked_hits(scores, EMBEDDING_CANDIDATES)
        .into_iter()
        .enumerate()
    {
        let (source, title, line) = key;
        let existing = results
            .keys()
            .find(|result| match result {
                ResultKey::Symbol(file, name, start) => {
                    file == &source && name == &title && *start == line
                }
                ResultKey::Document(file, heading, start) => {
                    file == &source && heading == &title && *start == line
                }
                ResultKey::Graph(_) | ResultKey::Embedding(_) => false,
            })
            .cloned();
        let contribution = score(rank, weight);
        match existing {
            Some(key) => {
                if let Some(result) = results.get_mut(&key) {
                    result.rrf_score += contribution;
                }
            }
            None => {
                results.insert(
                    ResultKey::Embedding(format!("{source}:{title}:{line}")),
                    HybridResult {
                        id: format!("sem:{source}:{title}:{line}"),
                        title,
                        source,
                        line_range: Some((line, line)),
                        category: "semantic".into(),
                        rrf_score: contribution,
                        snippet: String::new(),
                    },
                );
            }
        }
    }
}

/// Blend max-normalized rank fusion with max-normalized embedding similarity.
///
/// Equal-weight rank fusion measurably hurt source retrieval when the lexical
/// list was weaker, so the semantic share is explicit and configurable.
fn fuse_embedding(
    results: &mut BTreeMap<ResultKey, HybridResult>,
    scores: &BTreeMap<EmbeddingKey, f64>,
    weight: f64,
) {
    let max_rrf = results
        .values()
        .map(|result| result.rrf_score)
        .fold(0.0_f64, f64::max);
    if max_rrf <= 0.0 {
        return;
    }
    let weight = weight.clamp(0.0, 1.0);
    for result in results.values_mut() {
        let key = (
            result.source.clone(),
            result.title.clone(),
            result.line_range.map(|(start, _)| start).unwrap_or(0),
        );
        let semantic = scores.get(&key).copied().unwrap_or(0.0);
        let lexical = result.rrf_score / max_rrf;
        result.rrf_score = (1.0 - weight) * lexical + weight * semantic;
    }
}

fn normalized_path(path: &str) -> String {
    let path = path.replace('\\', "/");
    path.strip_prefix("./").unwrap_or(&path).to_owned()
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

    /// Rerank the fused results with embedding similarity.
    #[must_use]
    pub fn with_embedding(
        self,
        index: &'a EmbeddingIndex,
        query: &'a [f32],
        weight: f64,
    ) -> EmbeddingHybridRetriever<'a> {
        EmbeddingHybridRetriever {
            base: self,
            embedding: Some(index),
            embedding_query: Some(query),
            embedding_weight: weight,
        }
    }

    /// Execute the available searches and combine their ranks.
    pub fn query(&self, query_str: &str, limit: usize) -> Vec<HybridResult> {
        let results = self.collect_results(query_str);
        let mut sorted: Vec<_> = results.into_values().collect();
        sorted.sort_by(|a, b| b.rrf_score.total_cmp(&a.rrf_score));
        sorted.into_iter().take(limit).collect()
    }

    fn collect_results(&self, query_str: &str) -> BTreeMap<ResultKey, HybridResult> {
        let mut results: BTreeMap<ResultKey, HybridResult> = BTreeMap::new();
        let mut candidates = Candidates::new();

        if let Some(semantic) = self.semantic {
            let hits = semantic.search(query_str, 20);
            let counts = label_counts(
                semantic
                    .symbols
                    .iter()
                    .map(|symbol| (symbol.file_path.as_str(), symbol.name.as_str())),
                hits.iter()
                    .map(|symbol| (symbol.file_path.as_str(), symbol.name.as_str())),
            );
            for (rank, symbol) in hits.into_iter().enumerate() {
                let key = ResultKey::Symbol(
                    symbol.file_path.clone(),
                    symbol.name.clone(),
                    symbol.line_start,
                );
                let unique =
                    counts.get(&(symbol.file_path.as_str(), symbol.name.as_str())) == Some(&1);
                if unique && !symbol.file_path.is_empty() && !symbol.name.is_empty() {
                    candidates.insert(
                        ("code".into(), symbol.file_path.clone(), symbol.name.clone()),
                        Candidate {
                            key: key.clone(),
                            callable: matches!(
                                symbol.kind,
                                SymbolKind::Function | SymbolKind::Method | SymbolKind::Test
                            ),
                        },
                    );
                }
                let id = if unique {
                    format!("sym:{}:{}", symbol.file_path, symbol.name)
                } else {
                    format!(
                        "sym:{}:{}:{}",
                        symbol.file_path, symbol.name, symbol.line_start
                    )
                };
                results.entry(key).or_insert_with(|| HybridResult {
                    id,
                    title: symbol.name.clone(),
                    source: symbol.file_path.clone(),
                    line_range: Some((symbol.line_start, symbol.line_end)),
                    category: format!("code_{}", symbol.kind.as_str()),
                    rrf_score: score(rank, 1.0),
                    snippet: symbol.signature.clone(),
                });
            }
        }

        if let Some(docs) = self.doc_index {
            let hits = docs.search(query_str, 20);
            let counts = label_counts(
                docs.sections
                    .iter()
                    .map(|section| (section.file_path.as_str(), section.heading.as_str())),
                hits.iter()
                    .map(|doc| (doc.file_path.as_str(), doc.heading.as_str())),
            );
            // Counts borrow the search hits; release them before consuming hits.
            let counts: BTreeMap<(String, String), usize> = counts
                .into_iter()
                .map(|((file, label), count)| ((file.to_owned(), label.to_owned()), count))
                .collect();
            for (rank, doc) in hits.into_iter().enumerate() {
                let key =
                    ResultKey::Document(doc.file_path.clone(), doc.heading.clone(), doc.line_start);
                let unique = counts.get(&(doc.file_path.clone(), doc.heading.clone())) == Some(&1);
                if unique && !doc.file_path.is_empty() && !doc.heading.is_empty() {
                    candidates.insert(
                        (
                            "document".into(),
                            doc.file_path.clone(),
                            doc.heading.clone(),
                        ),
                        Candidate {
                            key: key.clone(),
                            callable: false,
                        },
                    );
                }
                let id = if unique {
                    format!("doc:{}:{}", doc.file_path, doc.heading)
                } else {
                    format!("doc:{}:{}:{}", doc.file_path, doc.heading, doc.line_start)
                };
                results.entry(key).or_insert(HybridResult {
                    id,
                    title: doc.heading,
                    source: doc.file_path,
                    line_range: Some((doc.line_start, doc.line_end)),
                    category: "documentation".into(),
                    rrf_score: score(rank, 1.0),
                    snippet: doc.excerpt,
                });
            }
        }

        if let Some(graph) = self.graph {
            let targets: BTreeSet<_> = candidates
                .keys()
                .map(|(kind, file, label)| (kind.as_str(), file.as_str(), label.as_str()))
                .collect();
            let mut counts = BTreeMap::new();
            for node in graph.nodes_by_id.values() {
                if let Some(file) = node.source_file.as_deref() {
                    let (label, _) = graph_label(&node.file_type, &node.label);
                    let identity = (node.file_type.as_str(), file, label);
                    if targets.contains(&identity) {
                        *counts.entry(identity).or_insert(0) += 1;
                    }
                }
            }
            for (rank, node) in graph.find_symbols(query_str, 20).into_iter().enumerate() {
                let file = node.source_file.as_deref().unwrap_or_default();
                let (label, callable) = graph_label(&node.file_type, &node.label);
                let unique = counts.get(&(node.file_type.as_str(), file, label)) == Some(&1);
                let matched = if unique {
                    candidates
                        .get(&(node.file_type.clone(), file.to_owned(), label.to_owned()))
                        .filter(|candidate| !callable || candidate.callable)
                } else {
                    None
                };
                let weight = score(rank, GRAPH_WEIGHT);
                if let Some(result) = matched.and_then(|candidate| results.get_mut(&candidate.key))
                {
                    result.rrf_score += weight;
                } else {
                    results.insert(
                        ResultKey::Graph(node.id.clone()),
                        HybridResult {
                            id: format!("graph:{}", node.id),
                            title: node.label.clone(),
                            source: file.to_owned(),
                            line_range: None,
                            category: format!("graph_{}", node.file_type),
                            rrf_score: weight,
                            snippet: format!(
                                "Graph entity: {} (deg {})",
                                node.label,
                                node.degree.unwrap_or(0)
                            ),
                        },
                    );
                }
            }
        }

        if let Some(dirty) = self.dirty_files {
            let paths: BTreeSet<_> = dirty
                .iter()
                .filter(|path| !path.is_empty())
                .map(|path| normalized_path(path))
                .collect();
            for result in results.values_mut() {
                if !result.source.is_empty() && paths.contains(&normalized_path(&result.source)) {
                    result.rrf_score += DIRTY_FILE_BOOST;
                }
            }
        }

        results
    }
}

impl<'a> EmbeddingHybridRetriever<'a> {
    /// Execute hybrid search and optionally rerank with embeddings.
    pub fn query(&self, query_str: &str, limit: usize) -> Vec<HybridResult> {
        let mut results = self.base.collect_results(query_str);
        if let (Some(index), Some(query)) = (self.embedding, self.embedding_query) {
            let scores = index.normalized_scores(query);
            if self.embedding_weight > 0.0 {
                add_embedding_candidates(&mut results, &scores, self.embedding_weight);
            }
            fuse_embedding(&mut results, &scores, self.embedding_weight);
        }
        let mut sorted: Vec<_> = results.into_values().collect();
        sorted.sort_by(|a, b| b.rrf_score.total_cmp(&a.rrf_score));
        sorted.into_iter().take(limit).collect()
    }
}

