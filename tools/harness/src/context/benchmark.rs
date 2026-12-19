//! Reproducible context-engineering benchmark suite.
//!
//! Every number in the report is measured from the project passed to
//! [`run_benchmarks`] at run time:
//!
//! - **Baseline**: tokens of dumping every corpus file that mentions a
//!   query term (the naive grep-and-dump strategy), estimated with the
//!   documented [`estimate_tokens`] heuristic — not a model tokenizer.
//! - **Graph-only**: tokens of the rendered knowledge-graph hits for the
//!   query, or `null` when no graph is loaded (never a fabricated value).
//! - **Full pipeline**: tokens of the rendered hybrid-retrieval hits.
//!   The measured LOD-2 repository-map size is reported once at report
//!   level (`repository_map_tokens`) instead of being charged to every
//!   scenario, since one map serves all queries in a session.
//! - **Tool bytes**: byte counts before/after running the deterministic
//!   RTK fallback compressor over the matched corpus text.
//!
//! Scenarios are derived from the loaded semantic index when available;
//! otherwise fixed probe queries are used and scenarios without any
//! matching corpus file are skipped. An empty result is reported as
//! empty averages with `target_met == false`, never invented numbers.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use super::budget::estimate_tokens;
use super::config::load_config;
use super::doc_index::DocIndex;
use super::graph::KnowledgeGraph;
use super::repomap::generate_map;
use super::retrieval::{HybridResult, HybridRetriever};
use super::rtk::compress_command_output;
use super::semantic::{SemanticIndex, SymbolKind};
use crate::error::Result;

/// Maximum number of corpus files measured per run (deterministic prefix
/// of the sorted file list).
const MAX_CORPUS_FILES: usize = 2000;
/// Maximum size of a single corpus file included in the measurement.
const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// Maximum bytes of matched text fed to the tool-output compressor.
const MAX_TOOL_SAMPLE_BYTES: usize = 64 * 1024;
/// Directories excluded from the measured corpus.
const EXCLUDED_DIRS: [&str; 5] = [".git", ".harness", "target", "graphify-out", "node_modules"];
/// Probe queries used when no semantic index is loaded.
const FALLBACK_QUERIES: [&str; 3] = ["error handling", "context budget", "verification evidence"];

/// A single benchmark scenario comparing measured pipelines for one query.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BenchmarkScenario {
    pub name: String,
    pub description: String,
    pub target_task: String,
    pub query: String,
    /// Tokens of dumping every corpus file matching the query (measured).
    pub baseline_tokens: usize,
    /// Tokens of rendered graph hits; `None` when no graph was loaded.
    pub graph_tokens: Option<usize>,
    /// Tokens of rendered retrieval hits (measured).
    pub full_pipeline_tokens: usize,
    pub token_reduction_pct: f64,
    /// Raw bytes of matched corpus text fed to the tool compressor.
    pub raw_tool_bytes: usize,
    /// Bytes after deterministic RTK fallback compression (measured).
    pub compressed_tool_bytes: usize,
    pub tool_bytes_reduction_pct: f64,
    pub retrieval_hits: usize,
    pub retrieval_elapsed_ms: u64,
}

/// Complete benchmark evaluation report.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ContextBenchmarkReport {
    pub generated_at: String,
    pub harness_version: String,
    /// Token estimator used for every token figure in this report.
    pub token_estimator: String,
    /// Number of corpus files measured (after exclusion and caps).
    pub corpus_file_count: usize,
    /// Total bytes of measured corpus files.
    pub corpus_bytes: usize,
    /// Total estimated tokens of the measured corpus.
    pub corpus_tokens: usize,
    /// Measured LOD-2 repository-map tokens (shared across scenarios).
    pub repository_map_tokens: usize,
    pub scenarios: Vec<BenchmarkScenario>,
    pub average_token_reduction_pct: f64,
    pub average_tool_reduction_pct: f64,
    pub target_met: bool,
}

/// One measured corpus file.
struct CorpusFile {
    rel_path: String,
    content: String,
}

/// Run all measured context-optimization benchmarks for `root` and persist
/// the report to `.harness/context/evaluations/benchmark_report.json`.
pub fn run_benchmarks(root: &Path) -> Result<ContextBenchmarkReport> {
    let cfg = load_config(root)?;
    let semantic = SemanticIndex::load(root)?.unwrap_or_default();
    let doc_idx = DocIndex::load(root)?.unwrap_or_default();
    let graph = KnowledgeGraph::load_optional(root, &cfg.graph.graph_path)?;

    let corpus = collect_corpus(root);
    let corpus_bytes: usize = corpus.iter().map(|f| f.content.len()).sum();
    let corpus_tokens: usize = corpus.iter().map(|f| estimate_tokens(&f.content)).sum();

    // Generate the LOD-2 map once and report its measured size at report
    // level; it is session-shared context, not a per-query cost.
    let repomap_tokens = generate_map(
        root,
        &semantic,
        graph.as_ref(),
        2,
        &super::config::RepoMapBudgets::default(),
    )
    .map(|m| m.token_estimate)
    .unwrap_or(0);

    let mut scenarios = Vec::new();
    for query in scenario_queries(&semantic) {
        if let Some(scenario) = evaluate_query(&query, &corpus, &semantic, &doc_idx, graph.as_ref())
        {
            scenarios.push(scenario);
        }
    }

    let (avg_token_red, avg_tool_red) = if scenarios.is_empty() {
        (0.0, 0.0)
    } else {
        (
            scenarios.iter().map(|s| s.token_reduction_pct).sum::<f64>() / scenarios.len() as f64,
            scenarios
                .iter()
                .map(|s| s.tool_bytes_reduction_pct)
                .sum::<f64>()
                / scenarios.len() as f64,
        )
    };

    // A target claim requires measured scenarios that actually retrieved
    // context; empty or hit-less runs never report success.
    let target_met = !scenarios.is_empty()
        && scenarios.iter().all(|s| s.retrieval_hits > 0)
        && avg_token_red >= 40.0
        && avg_tool_red >= 50.0;

    let report = ContextBenchmarkReport {
        generated_at: crate::store::now_rfc3339(),
        harness_version: env!("CARGO_PKG_VERSION").to_string(),
        token_estimator: "estimate_tokens heuristic (max of chars/3.8, words*1.3); \
                          not a model tokenizer"
            .to_string(),
        corpus_file_count: corpus.len(),
        corpus_bytes,
        corpus_tokens,
        repository_map_tokens: repomap_tokens,
        scenarios,
        average_token_reduction_pct: avg_token_red,
        average_tool_reduction_pct: avg_tool_red,
        target_met,
    };

    let eval_dir = root.join(".harness/context/evaluations");
    let _ = fs::create_dir_all(&eval_dir);
    let _ = fs::write(
        eval_dir.join("benchmark_report.json"),
        serde_json::to_string_pretty(&report)?,
    );

    Ok(report)
}

/// Deterministic probe queries: up to five evenly spaced public type
/// symbol names (structs, traits, enums with at least eight characters,
/// so generic method names like `fail` cannot dominate the baseline)
/// from the semantic index, else the fixed fallback probes.
fn scenario_queries(semantic: &SemanticIndex) -> Vec<String> {
    let mut names: Vec<&str> = semantic
        .symbols
        .iter()
        .filter(|s| {
            s.is_public
                && s.name.chars().count() >= 8
                && matches!(
                    s.kind,
                    SymbolKind::Struct | SymbolKind::Trait | SymbolKind::Enum
                )
        })
        .map(|s| s.name.as_str())
        .collect();
    names.sort_unstable();
    names.dedup();
    if names.is_empty() {
        return FALLBACK_QUERIES.iter().map(|q| (*q).to_string()).collect();
    }
    let step = names.len().div_ceil(5).max(1);
    names
        .iter()
        .step_by(step)
        .take(5)
        .map(|n| (*n).to_string())
        .collect()
}

/// Measure one query. Returns `None` when no corpus file matches, so the
/// scenario is skipped instead of reporting a fabricated baseline.
fn evaluate_query(
    query: &str,
    corpus: &[CorpusFile],
    semantic: &SemanticIndex,
    doc_idx: &DocIndex,
    graph: Option<&KnowledgeGraph>,
) -> Option<BenchmarkScenario> {
    let terms = query_terms(query);
    let phrase = query.to_lowercase();
    let matched: Vec<&CorpusFile> = corpus
        .iter()
        .filter(|f| {
            let haystack = f.content.to_lowercase();
            // Single-term queries match the whole term (symbol names are
            // not split, so `render_report` cannot match every `render`);
            // multi-word probes match on any term.
            if query.contains(' ') {
                terms.iter().any(|t| haystack.contains(t))
            } else {
                haystack.contains(&phrase)
            }
        })
        .collect();
    if matched.is_empty() {
        return None;
    }

    let baseline_tokens: usize = matched.iter().map(|f| estimate_tokens(&f.content)).sum();

    let graph_tokens = graph.map(|g| {
        let rendered = g
            .find_symbols(query, 5)
            .iter()
            .map(|node| {
                format!(
                    "{} ({})",
                    node.label,
                    node.source_file.as_deref().unwrap_or_default()
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        estimate_tokens(&rendered)
    });

    let retriever = HybridRetriever::new(Some(semantic), Some(doc_idx), graph, None);
    let started = Instant::now();
    let results = retriever.query(query, 6);
    let retrieval_elapsed_ms = started.elapsed().as_millis() as u64;
    let full_pipeline_tokens = estimate_tokens(&render_hits(&results));

    let raw_tool: String = matched
        .iter()
        .map(|f| f.content.as_str())
        .collect::<Vec<_>>()
        .join("\n")
        .chars()
        .take(MAX_TOOL_SAMPLE_BYTES)
        .collect();
    let compressed_tool = compress_command_output("cargo", &["check"], &raw_tool, true);
    let raw_tool_bytes = raw_tool.len();
    let compressed_tool_bytes = compressed_tool.len();

    let token_reduction_pct = reduction_pct(baseline_tokens, full_pipeline_tokens);
    let tool_bytes_reduction_pct = reduction_pct(raw_tool_bytes, compressed_tool_bytes);

    Some(BenchmarkScenario {
        name: format!("query: {query}"),
        description: format!(
            "Measured pipelines for query `{query}` over {} matching corpus file(s)",
            matched.len()
        ),
        target_task: query.to_string(),
        query: query.to_string(),
        baseline_tokens,
        graph_tokens,
        full_pipeline_tokens,
        token_reduction_pct,
        raw_tool_bytes,
        compressed_tool_bytes,
        tool_bytes_reduction_pct,
        retrieval_hits: results.len(),
        retrieval_elapsed_ms,
    })
}

/// Render retrieval hits exactly as they would enter a context package.
fn render_hits(results: &[HybridResult]) -> String {
    results
        .iter()
        .map(|r| format!("{} [{}] {}", r.title, r.source, r.snippet))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Lowercase alphanumeric query terms of at least three characters.
fn query_terms(query: &str) -> Vec<String> {
    query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| t.chars().count() >= 3)
        .map(|t| t.to_lowercase())
        .collect()
}

/// Percentage reduction from `baseline` to `optimized`; `0.0` with no baseline.
fn reduction_pct(baseline: usize, optimized: usize) -> f64 {
    if baseline == 0 {
        0.0
    } else {
        ((baseline.saturating_sub(optimized)) as f64 / baseline as f64) * 100.0
    }
}

/// Collect the measured corpus: text files under `root`, sorted by path,
/// with excluded directories and size/count caps applied deterministically.
fn collect_corpus(root: &Path) -> Vec<CorpusFile> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if path.is_dir() {
                if !EXCLUDED_DIRS.contains(&name.as_str()) {
                    stack.push(path);
                }
                continue;
            }
            if !is_text_corpus_file(&path) {
                continue;
            }
            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            if meta.len() > MAX_FILE_BYTES {
                continue;
            }
            let Ok(content) = fs::read_to_string(&path) else {
                continue;
            };
            let rel_path = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            files.push(CorpusFile { rel_path, content });
        }
    }
    files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    files.truncate(MAX_CORPUS_FILES);
    files
}

fn is_text_corpus_file(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()),
        Some("rs" | "md" | "toml" | "txt")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::{build_doc_index, build_semantic_index};

    fn write(path: &Path, content: &str) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, content)?;
        Ok(())
    }

    #[test]
    fn benchmark_measures_the_actual_corpus() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let filler = "fn unrelated_helper() {}\n".repeat(40);
        write(
            &root.join("tools/fixture-crate/Cargo.toml"),
            "[package]\nname = \"fixture-crate\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )?;
        write(
            &root.join("tools/fixture-crate/src/lib.rs"),
            &format!("pub struct AlphaWidget;\n{filler}pub struct BetaWidget;\n"),
        )?;
        write(
            &root.join("docs/guide.md"),
            "# AlphaWidget guide\n\nHow AlphaWidget integrates with the harness.\n",
        )?;
        build_semantic_index(root)?;
        build_doc_index(root)?;

        let report = run_benchmarks(root)?;

        assert!(report.corpus_file_count >= 2);
        assert!(report.corpus_bytes > 0);
        assert!(report.corpus_tokens > 0);
        assert!(!report.scenarios.is_empty(), "expected measured scenarios");
        for scenario in &report.scenarios {
            assert!(scenario.baseline_tokens > 0);
            let expected = reduction_pct(scenario.baseline_tokens, scenario.full_pipeline_tokens);
            assert!((scenario.token_reduction_pct - expected).abs() < f64::EPSILON);
            let expected_tool =
                reduction_pct(scenario.raw_tool_bytes, scenario.compressed_tool_bytes);
            assert!((scenario.tool_bytes_reduction_pct - expected_tool).abs() < f64::EPSILON);
            assert!(scenario.raw_tool_bytes > 0);
        }
        // Hit-less or empty runs must never claim the target.
        if report.scenarios.iter().any(|s| s.retrieval_hits == 0) {
            assert!(!report.target_met);
        }
        Ok(())
    }

    #[test]
    fn benchmark_on_empty_corpus_reports_no_scenarios() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let report = run_benchmarks(tmp.path())?;
        assert_eq!(report.corpus_file_count, 0);
        assert!(report.scenarios.is_empty());
        assert_eq!(report.average_token_reduction_pct, 0.0);
        assert_eq!(report.average_tool_reduction_pct, 0.0);
        assert!(!report.target_met);
        Ok(())
    }
}
