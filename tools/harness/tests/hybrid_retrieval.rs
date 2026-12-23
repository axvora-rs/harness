#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::process::Command;

use axvora_harness::context::doc_index::DocSection;
use axvora_harness::context::embedding::{EmbeddingEntry, EmbeddingIndex};
use axvora_harness::context::graph::GraphNode;
use axvora_harness::context::{
    DocIndex, HybridRetriever, KnowledgeGraph, SemanticIndex, SemanticSymbol, SymbolKind,
    detect_dirty_files,
};

fn symbol(file: &str, line: usize) -> SemanticSymbol {
    SemanticSymbol {
        name: "Widget".into(),
        kind: SymbolKind::Struct,
        crate_name: "fixture".into(),
        file_path: file.into(),
        line_start: line,
        line_end: line,
        signature: "pub struct Widget;".into(),
        is_public: true,
        feature_gate: None,
        doc_summary: None,
        dependencies: Vec::new(),
    }
}

fn graph_node(id: &str, file: &str, label: &str, file_type: &str) -> GraphNode {
    GraphNode {
        id: id.into(),
        label: label.into(),
        file_type: file_type.into(),
        source_file: Some(file.into()),
        community: None,
        degree: None,
    }
}

fn graph(nodes: Vec<GraphNode>) -> KnowledgeGraph {
    KnowledgeGraph {
        root: PathBuf::new(),
        nodes_by_id: nodes.into_iter().map(|n| (n.id.clone(), n)).collect(),
        outgoing: BTreeMap::new(),
        incoming: BTreeMap::new(),
        community_labels: BTreeMap::new(),
    }
}

fn close(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-10, "{actual} != {expected}");
}

#[test]
fn fuses_unique_code_and_graph_identity() {
    let semantic = SemanticIndex {
        symbols: vec![symbol("src/lib.rs", 7)],
        ..Default::default()
    };
    let graph = graph(vec![graph_node("widget", "src/lib.rs", "Widget", "code")]);
    let results =
        HybridRetriever::new(Some(&semantic), None, Some(&graph), None).query("Widget", 10);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].line_range, Some((7, 7)));
    assert_eq!(results[0].category, "code_struct");
    close(results[0].rrf_score, 1.85 / 61.0);
}

#[test]
fn fuses_unique_document_and_graph_identity() {
    let docs = DocIndex {
        sections: vec![DocSection {
            file_path: "docs/widget.md".into(),
            heading: "Widget".into(),
            level: 1,
            line_start: 2,
            line_end: 5,
            content: "Widget guide".into(),
            terms: BTreeSet::from(["widget".into()]),
        }],
        term_postings: BTreeMap::from([("widget".into(), vec![0])]),
        ..Default::default()
    };
    let graph = graph(vec![graph_node(
        "widget",
        "docs/widget.md",
        "Widget",
        "document",
    )]);
    let results = HybridRetriever::new(None, Some(&docs), Some(&graph), None).query("Widget", 10);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].line_range, Some((2, 5)));
    assert_eq!(results[0].category, "documentation");
    close(results[0].rrf_score, 1.85 / 61.0);
}

#[test]
fn ambiguous_or_different_graph_entities_do_not_fuse() {
    let semantic = SemanticIndex {
        symbols: vec![symbol("src/lib.rs", 7), symbol("src/lib.rs", 20)],
        ..Default::default()
    };
    let graph = graph(vec![
        graph_node("widget", "src/lib.rs", "Widget", "code"),
        graph_node("other", "other/lib.rs", "Widget", "code"),
        graph_node("concept", "src/lib.rs", "Widget", "concept"),
    ]);
    let results =
        HybridRetriever::new(Some(&semantic), None, Some(&graph), None).query("Widget", 10);
    assert_eq!(results.len(), 5);
    assert!(results.iter().all(|result| result.rrf_score <= 1.0 / 61.0));
    assert_ne!(results[0].id, results[1].id);
}

#[test]
fn duplicate_graph_labels_do_not_amplify_a_single_symbol() {
    let semantic = SemanticIndex {
        symbols: vec![symbol("src/lib.rs", 7)],
        ..Default::default()
    };
    let graph = graph(vec![
        graph_node("first", "src/lib.rs", "Widget", "code"),
        graph_node("second", "src/lib.rs", "Widget", "code"),
    ]);
    let results =
        HybridRetriever::new(Some(&semantic), None, Some(&graph), None).query("Widget", 10);
    assert_eq!(results.len(), 3);
    let symbol = results
        .iter()
        .find(|result| result.category == "code_struct")
        .unwrap();
    close(symbol.rrf_score, 1.0 / 61.0);
}

#[test]
fn graphify_callable_labels_match_only_callable_symbols() {
    for (label, kind) in [
        ("run_widget()", SymbolKind::Function),
        (".run_widget()", SymbolKind::Method),
    ] {
        let semantic = SemanticIndex {
            symbols: vec![SemanticSymbol {
                name: "run_widget".into(),
                kind,
                signature: "fn run_widget()".into(),
                ..symbol("src/lib.rs", 7)
            }],
            ..Default::default()
        };
        let node: GraphNode = serde_json::from_value(serde_json::json!({
            "id": "run_widget", "label": label, "file_type": "code",
            "source_file": "src/lib.rs", "source_location": "L7"
        }))
        .unwrap();
        let graph = graph(vec![node]);
        let results =
            HybridRetriever::new(Some(&semantic), None, Some(&graph), None).query("run_widget", 10);
        assert_eq!(results.len(), 1);
        close(results[0].rrf_score, 1.85 / 61.0);
    }

    let semantic = SemanticIndex {
        symbols: vec![symbol("src/lib.rs", 7)],
        ..Default::default()
    };
    let graph = graph(vec![graph_node("widget", "src/lib.rs", "Widget()", "code")]);
    let results =
        HybridRetriever::new(Some(&semantic), None, Some(&graph), None).query("Widget", 10);
    assert_eq!(results.len(), 2);
}

#[test]
fn graphify_callable_normalization_does_not_merge_ambiguous_nodes() {
    let semantic = SemanticIndex {
        symbols: vec![SemanticSymbol {
            name: "run_widget".into(),
            kind: SymbolKind::Function,
            ..symbol("src/lib.rs", 7)
        }],
        ..Default::default()
    };
    let graph = graph(vec![
        graph_node("function", "src/lib.rs", "run_widget()", "code"),
        graph_node("method", "src/lib.rs", ".run_widget()", "code"),
    ]);
    let results =
        HybridRetriever::new(Some(&semantic), None, Some(&graph), None).query("run_widget", 10);
    assert_eq!(results.len(), 3);
    let symbol = results
        .iter()
        .find(|result| result.category == "code_function")
        .unwrap();
    close(symbol.rrf_score, 1.0 / 61.0);
}

#[test]
fn embedding_rerank_promotes_semantic_match_without_adding_results() {
    let semantic = SemanticIndex {
        symbols: vec![
            SemanticSymbol {
                name: "Widget".into(),
                ..symbol("src/cache.rs", 3)
            },
            SemanticSymbol {
                name: "WidgetEngine".into(),
                ..symbol("src/widget.rs", 9)
            },
        ],
        ..Default::default()
    };
    let mut embedding = EmbeddingIndex::default();
    for (source, title, line_start, vector) in [
        ("src/cache.rs", "Widget", 3, vec![0.0, 1.0]),
        ("src/widget.rs", "WidgetEngine", 9, vec![1.0, 0.0]),
        ("src/engine.rs", "Engine", 5, vec![0.9, 0.1]),
    ] {
        embedding
            .push(
                EmbeddingEntry {
                    source: source.into(),
                    title: title.into(),
                    line_start,
                    fingerprint: format!("{source}:{line_start}"),
                },
                vector,
            )
            .expect("embedding push");
    }
    let query_vector = [1.0_f32, 0.0];

    let base = HybridRetriever::new(Some(&semantic), None, None, None).query("Widget", 10);
    assert_eq!(base[0].id, "sym:src/cache.rs:Widget");

    let neutral = HybridRetriever::new(Some(&semantic), None, None, None)
        .with_embedding(&embedding, &query_vector, 0.0)
        .query("Widget", 10);
    assert_eq!(
        neutral.iter().map(|r| &r.id).collect::<Vec<_>>(),
        base.iter().map(|r| &r.id).collect::<Vec<_>>()
    );

    let reranked = HybridRetriever::new(Some(&semantic), None, None, None)
        .with_embedding(&embedding, &query_vector, 0.7)
        .query("Widget", 10);
    assert_eq!(reranked.len(), base.len() + 1);
    assert_eq!(reranked[0].id, "sym:src/widget.rs:WidgetEngine");
    assert!(
        reranked
            .iter()
            .any(|r| r.id == "sem:src/engine.rs:Engine:5")
    );
}

#[test]
fn git_status_preserves_renames_and_unquoted_paths() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .current_dir(root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init", "-q"]);
    fs::write(root.join("old.rs"), "old content").unwrap();
    git(&["add", "old.rs"]);
    git(&[
        "-c",
        "user.name=Fixture",
        "-c",
        "user.email=fixture@example.invalid",
        "-c",
        "commit.gpgsign=false",
        "-c",
        "core.hooksPath=.no-hooks",
        "commit",
        "-qm",
        "fixture",
    ]);
    git(&["mv", "old.rs", "new.rs"]);
    fs::create_dir(root.join("nested")).unwrap();
    fs::write(root.join("nested/üñicode.rs"), "untracked").unwrap();
    #[cfg(unix)]
    fs::write(root.join("quote\"and\nnewline.rs"), "untracked").unwrap();
    let dirty = detect_dirty_files(root);
    assert!(dirty.contains("old.rs"));
    assert!(dirty.contains("new.rs"));
    assert!(dirty.contains("nested/üñicode.rs"));
    #[cfg(unix)]
    assert!(dirty.contains("quote\"and\nnewline.rs"));
}

#[test]
fn dirty_boost_requires_exact_path_and_is_applied_once() {
    let semantic = SemanticIndex {
        symbols: vec![
            symbol("src/lib.rs", 1),
            symbol("src/lib.rs.bak", 2),
            symbol("other/src/lib.rs", 3),
        ],
        ..Default::default()
    };
    let dirty = ["src/lib.rs".into(), "src/lib.rs".into(), "".into()];
    let base = HybridRetriever::new(Some(&semantic), None, None, None).query("Widget", 10);
    let boosted =
        HybridRetriever::new(Some(&semantic), None, None, Some(&dirty)).query("Widget", 10);
    for result in boosted {
        let previous = base.iter().find(|item| item.id == result.id).unwrap();
        let delta = result.rrf_score - previous.rrf_score;
        if result.source == "src/lib.rs" {
            close(delta, 0.005);
        } else {
            close(delta, 0.0);
        }
    }
}
