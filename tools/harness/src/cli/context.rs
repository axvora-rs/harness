use super::{ContextAction, Harness, HarnessError, Result, print_json};

pub(super) fn dispatch(
    h: &Harness,
    action: Option<ContextAction>,
    task: Option<String>,
    profile: Option<String>,
    json: bool,
) -> Result<()> {
    match action {
        Some(ContextAction::Init) => {
            let msg = crate::context::init(h.root())?;
            if json {
                print_json(&serde_json::json!({ "status": "ok", "message": msg }))?;
            } else {
                println!("{msg}");
            }
        }
        Some(ContextAction::Index) => {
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
        }
        Some(ContextAction::Update) => {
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
        Some(ContextAction::Status) => {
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
        Some(ContextAction::Query { query, limit }) => {
            let cfg = crate::context::load_config(h.root())?;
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
            let results = retriever.query(&query, limit);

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
        Some(ContextAction::Map { lod }) => {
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
        Some(ContextAction::Impact { target, depth }) => {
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
        Some(ContextAction::Task { task, profile }) => {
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
        Some(ContextAction::Compact) => {
            let compacted = crate::context::compact_session(h)?;
            if json {
                print_json(&serde_json::json!({ "status": "ok", "compacted": compacted }))?;
            } else {
                println!("{compacted}");
                println!("Session compacted and persisted to .harness/context/memory/.");
            }
        }
        Some(ContextAction::Usage) => {
            let analytics = crate::context::UsageAnalytics::load(h.root())?;
            if json {
                print_json(&analytics)?;
            } else {
                println!("{}", analytics.render_report());
            }
        }
        Some(ContextAction::Benchmark) => {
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
        Some(ContextAction::Doctor) => {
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
        Some(ContextAction::Evaluate) => {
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
