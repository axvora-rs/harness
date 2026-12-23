use clap::Subcommand;

/// Context Engine subcommands (0.2.0 public shape).
#[derive(Subcommand, Debug)]
pub enum ContextAction {
    /// Initialize context engine state and directories.
    Init,
    /// Build or re-index code and documentation.
    Index,
    /// Incrementally update indexes based on git-diff and file hashes.
    Update,
    /// Show context engine status, index freshness, and graph scale.
    Status,
    /// Search code symbols, docs, and knowledge graph using hybrid RRF.
    Query {
        query: String,
        #[arg(long, default_value_t = 10)]
        limit: usize,
    },
    /// Generate a token-budgeted repository map (LOD 0-4).
    Map {
        #[arg(default_value_t = 2)]
        lod: u8,
    },
    /// Perform change impact analysis on a module or symbol.
    Impact {
        target: String,
        #[arg(long, default_value_t = 2)]
        depth: usize,
    },
    /// Assemble a task-specific context package.
    Task {
        task: Option<String>,
        #[arg(long)]
        profile: Option<String>,
    },
    /// Safely compact session state and handoff into structured persistent memory.
    Compact,
    /// Show token usage and tool output optimization analytics.
    Usage,
    /// Run reproducible context optimization benchmarks.
    Benchmark,
    /// Validate context engine health and tool availability.
    Doctor,
    /// Run comprehensive context evaluation comparing pipelines.
    Evaluate,
}


/// Full context CLI actions used by the binary (includes additive flags).
#[derive(Subcommand, Debug)]
pub enum AppContextAction {
    Init,
    Index {
        #[arg(long)]
        embeddings: bool,
    },
    Update,
    Status,
    Query {
        query: String,
        #[arg(long, default_value_t = 10)]
        limit: usize,
        #[arg(long)]
        semantic: bool,
    },
    Map {
        #[arg(default_value_t = 2)]
        lod: u8,
    },
    Impact {
        target: String,
        #[arg(long, default_value_t = 2)]
        depth: usize,
    },
    Task {
        task: Option<String>,
        #[arg(long)]
        profile: Option<String>,
    },
    Compact,
    Usage,
    Benchmark,
    Doctor,
    Evaluate,
}

use super::{Harness, HarnessError, Result, print_json};

pub(super) fn dispatch(
    h: &Harness,
    action: Option<AppContextAction>,
    task: Option<String>,
    profile: Option<String>,
    json: bool,
) -> Result<()> {
    match action {
        Some(AppContextAction::Init) => {
            let msg = crate::context::init(h.root())?;
            if json {
                print_json(&serde_json::json!({ "status": "ok", "message": msg }))?;
            } else {
                println!("{msg}");
            }
        }
        Some(AppContextAction::Index { embeddings }) => {
            let summary = crate::context::index_all(h.root())?;
            if json {
                print_json(&summary)?;
            } else {
                println!("Context indexing completed:");
                println!("  Crates indexed: {}", summary.crates_indexed);
                println!("  Symbols indexed: {}", summary.symbols_indexed);
                println!("  Documents indexed: {}", summary.documents_indexed);
                println!("  Doc sections: {}", summary.sections_indexed);
                println!(
                    "  Fingerprinted files: {}",
                    summary.total_files_fingerprinted
                );
            }
            if embeddings {
                let cfg = crate::context::load_config_file(h.root())?;
                let update = crate::context::update_embedding_index(
                    h.root(),
                    &cfg.embeddings.model,
                    cfg.embeddings.max_chars,
                )?;
                let index = &update.index;
                if json {
                    print_json(&serde_json::json!({
                        "status": "ok", "entries": index.len(),
                        "dimensions": index.dimensions, "files": index.file_count(),
                        "embedding_model": index.model, "reused": update.reused,
                        "embedded": update.embedded, "removed": update.removed,
                    }))?;
                } else {
                    println!("{update}");
                }
            }
        }
        Some(AppContextAction::Update) => {
            let summary = crate::context::update_incremental(h.root())?;
            if json {
                print_json(&summary)?;
            } else {
                println!("Context incremental update completed:");
                println!("  Dirty files: {}", summary.dirty_files_count);
                println!("  Modified files: {}", summary.modified_files_count);
                println!("  Deleted files: {}", summary.deleted_files_count);
                println!("  Reindexed: {}", summary.reindexed);
                println!("  Total symbols: {}", summary.total_symbols);
            }
        }
        Some(AppContextAction::Status) => {
            let status = crate::context::status(h.root())?;
            if json {
                print_json(&status)?;
            } else {
                println!("AXVORA Context Engine Status (v{})", status.version);
                println!(
                    "  Freshness: {}",
                    if status.is_fresh { "FRESH" } else { "STALE" }
                );
                println!("  Indexed files: {}", status.indexed_files);
                println!("  Modified files: {}", status.modified_files);
                println!(
                    "  Crates: {} ({} symbols)",
                    status.crates_count, status.symbols_count
                );
                println!("  Doc sections: {}", status.doc_sections);
                println!(
                    "  Graph: {} nodes, {} edges",
                    status.graph_nodes, status.graph_edges
                );
                println!(
                    "  RTK proxy: {} ({})",
                    if status.rtk_enabled {
                        "enabled"
                    } else {
                        "disabled"
                    },
                    if status.rtk_active {
                        "active"
                    } else {
                        "fallback"
                    }
                );
            }
        }
        Some(AppContextAction::Query {
            query,
            limit,
            semantic: semantic_query,
        }) => {
            let cfg = crate::context::load_config_file(h.root())?;
            let semantic = crate::context::SemanticIndex::load(h.root())?;
            let doc_idx = crate::context::DocIndex::load(h.root())?;
            let graph =
                crate::context::KnowledgeGraph::load_optional(h.root(), &cfg.graph.graph_path)?;
            let dirty = crate::context::detect_dirty_files(h.root());
            let dirty_vec: Vec<String> = dirty.into_iter().collect();

            let retriever = crate::context::HybridRetriever::new(
                semantic.as_ref(),
                doc_idx.as_ref(),
                graph.as_ref(),
                Some(&dirty_vec),
            );
            let embedding_index = if semantic_query {
                Some(
                    crate::context::EmbeddingIndex::load(h.root())?.ok_or_else(|| {
                        HarnessError::State(
                            "embedding index missing; run `context index --embeddings`".to_string(),
                        )
                    })?,
                )
            } else {
                None
            };
            let query_vector = match embedding_index.as_ref() {
                Some(index) if crate::context::text::needs_embedding(&query) => {
                    let embedder = crate::context::local_embedder(&cfg.embeddings.model)?;
                    Some(crate::context::embed_query(
                        embedder.as_ref(),
                        &query,
                        index,
                    )?)
                }
                _ => None,
            };
            let results = match (embedding_index.as_ref(), query_vector.as_deref()) {
                (Some(index), Some(vector)) => retriever
                    .with_embedding(index, vector, cfg.embeddings.weight)
                    .query(&query, limit),
                _ => retriever.query(&query, limit),
            };

            if json {
                print_json(&results)?;
            } else {
                println!(
                    "Hybrid Query Results for '{query}' ({} matches):\n",
                    results.len()
                );
                for r in results {
                    let line_str = r
                        .line_range
                        .map(|(s, e)| format!(":{s}-{e}"))
                        .unwrap_or_default();
                    println!(
                        "- [{:.4}] {} ({}) — {}{}",
                        r.rrf_score, r.title, r.category, r.source, line_str
                    );
                    if !r.snippet.is_empty() {
                        println!("    {}", r.snippet.lines().next().unwrap_or(""));
                    }
                }
            }
        }
        Some(AppContextAction::Map { lod }) => {
            let cfg = crate::context::load_config(h.root())?;
            let semantic = crate::context::SemanticIndex::load(h.root())?.ok_or_else(|| {
                HarnessError::State(
                    "semantic index missing; run `just context-index` first".to_string(),
                )
            })?;
            let graph =
                crate::context::KnowledgeGraph::load_optional(h.root(), &cfg.graph.graph_path)?;

            let map = crate::context::generate_map(
                h.root(),
                &semantic,
                graph.as_ref(),
                lod,
                &cfg.repomap.budgets,
            )?;
            map.cache(h.root())?;
            if json {
                print_json(&map)?;
            } else {
                println!("{}", map.content);
                eprintln!(
                    "\n[RepoMap LOD {lod}: ~{} tokens, budget: {}]",
                    map.token_estimate, map.max_budget
                );
            }
        }
        Some(AppContextAction::Impact { target, depth }) => {
            let cfg = crate::context::load_config(h.root())?;
            let graph = crate::context::KnowledgeGraph::load(h.root(), &cfg.graph.graph_path)?;
            let impact = graph.impact_analysis(&target, depth);

            if json {
                print_json(&impact)?;
            } else {
                println!("Change Impact Analysis for '{target}':");
                println!("  Matching roots: {:?}", impact.matching_roots);
                println!("  Total affected nodes: {}", impact.affected_nodes_count);
                println!("  Dependent crates: {:?}", impact.dependent_crates);
                println!("  Direct relations (up to 25):");
                for rel in &impact.direct_relations {
                    println!(
                        "    - {} --{}--> {}",
                        rel.caller_label, rel.relation, rel.target_id
                    );
                }
            }
        }
        Some(AppContextAction::Task { task, profile }) => {
            let target_task = task.as_deref();
            let prof = profile.as_deref();
            let pkg = crate::context::assemble_task_context(h, target_task, prof)?;
            if json {
                print_json(&pkg)?;
            } else {
                println!("{}", pkg.content);
                eprintln!(
                    "\n[Task Context Package: ~{} tokens (budget: {})]",
                    pkg.estimated_tokens, pkg.max_budget
                );
            }
        }
        Some(AppContextAction::Compact) => {
            let compacted = crate::context::compact_session(h)?;
            if json {
                print_json(&serde_json::json!({ "status": "ok", "compacted": compacted }))?;
            } else {
                println!("{compacted}");
                println!("Session compacted and persisted to .harness/context/memory/.");
            }
        }
        Some(AppContextAction::Usage) => {
            let analytics = crate::context::UsageAnalytics::load(h.root())?;
            if json {
                print_json(&analytics)?;
            } else {
                println!("{}", analytics.render_report());
            }
        }
        Some(AppContextAction::Benchmark) => {
            let report = crate::context::run_benchmarks(h.root())?;
            if json {
                print_json(&report)?;
            } else {
                println!("AXVORA Context Engineering Benchmarks");
                println!("Generated at: {}", report.generated_at);
                println!(
                    "Corpus: {} files, {} bytes, ~{} tokens ({})",
                    report.corpus_file_count,
                    report.corpus_bytes,
                    report.corpus_tokens,
                    report.token_estimator
                );
                println!(
                    "Repository map (LOD 2, shared): ~{} tokens",
                    report.repository_map_tokens
                );
                println!(
                    "Average token reduction: {:.1}%",
                    report.average_token_reduction_pct
                );
                println!(
                    "Average tool output byte reduction: {:.1}%",
                    report.average_tool_reduction_pct
                );
                println!(
                    "Optimization target met (>=40% tokens, >=50% tool bytes): {}",
                    report.target_met
                );
                println!("\nScenarios:");
                for s in &report.scenarios {
                    println!(
                        "- {}: baseline {} tokens -> optimized {} tokens (-{:.1}%), tool bytes (-{:.1}%)",
                        s.name,
                        s.baseline_tokens,
                        s.full_pipeline_tokens,
                        s.token_reduction_pct,
                        s.tool_bytes_reduction_pct
                    );
                }
            }
        }
        Some(AppContextAction::Doctor) => {
            let report = crate::context::run_doctor(h.root())?;
            if json {
                print_json(&report)?;
            } else {
                println!("AXVORA Context Engine Doctor Report");
                println!(
                    "Overall Health: {}",
                    if report.healthy {
                        "HEALTHY"
                    } else {
                        "ATTENTION NEEDED"
                    }
                );
                for item in &report.items {
                    println!("- [{}] {}: {}", item.status, item.name, item.message);
                    if let Some(detail) = &item.detail {
                        println!("    {}", detail);
                    }
                }
            }
        }
        Some(AppContextAction::Evaluate) => {
            let report = crate::context::run_benchmarks(h.root())?;
            if json {
                print_json(&report)?;
            } else {
                println!(
                    "AXVORA Context Evaluation Completed (report saved to .harness/context/evaluations/benchmark_report.json)"
                );
                println!(
                    "Token reduction: {:.1}%, Tool output compression: {:.1}%",
                    report.average_token_reduction_pct, report.average_tool_reduction_pct
                );
            }
        }
        None => {
            let target_task = task.as_deref();
            let prof = profile.as_deref();
            let pkg = crate::context::assemble_task_context(h, target_task, prof)?;
            if json {
                print_json(&pkg)?;
            } else {
                println!("{}", pkg.content);
            }
        }
    }
    Ok(())
}
