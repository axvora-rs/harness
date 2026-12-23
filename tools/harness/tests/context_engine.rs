#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fs;

use axvora_harness::Harness;
use axvora_harness::context::{
    BudgetCategory, BudgetTracker, ContextProfile, DocIndex, KnowledgeGraph, RepoMapBudgets,
    SemanticIndex, assemble_task_context, assemble_task_context_detailed, build_semantic_index,
    estimate_tokens, generate_map, load_config, run_benchmarks, run_doctor,
};

fn context_fixture() -> tempfile::TempDir {
    let temp = tempfile::tempdir().expect("temporary project root");
    let root = temp.path();
    fs::create_dir_all(root.join("crates/sample/src")).unwrap();
    fs::create_dir_all(root.join("docs")).unwrap();
    fs::write(
        root.join("crates/sample/Cargo.toml"),
        "[package]\nname = \"sample\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .unwrap();
    fs::write(
        root.join("crates/sample/src/lib.rs"),
        "pub enum FixtureError { Missing }\npub fn use_fixture_error() -> FixtureError { FixtureError::Missing }\npub(crate) struct InternalOnly;\n",
    )
    .unwrap();
    fs::write(
        root.join("docs/architecture.md"),
        "# Architecture Rules\n\nThe fixture keeps architecture rules explicit.\n",
    )
    .unwrap();

    axvora_harness::store::init(root).expect("initialize harness files");
    axvora_harness::context::init(root).expect("initialize context engine");
    fs::write(
        root.join(".harness/requirements.toml"),
        "[[requirements]]\nid = \"CTX-001\"\ntitle = \"Context fixture\"\ndescription = \"Verify bounded context assembly.\"\nacceptance = [\"Include the acceptance criterion.\"]\nimplementation = [\"crates/sample/src\"]\ntags = [\"FixtureError\"]\n",
    )
    .unwrap();
    axvora_harness::tasks::sync(&Harness::open(root).expect("open fixture harness"))
        .expect("sync fixture task");
    axvora_harness::context::index_all(root).expect("index fixture source and docs");

    fs::create_dir_all(root.join("graphify-out")).unwrap();
    fs::write(
        root.join("graphify-out/graph.json"),
        r#"{
            "nodes": [
                {"id":"sample::FixtureError","label":"FixtureError","source_file":"crates/sample/src/lib.rs"},
                {"id":"sample::use_fixture_error","label":"use_fixture_error","source_file":"crates/sample/src/lib.rs"}
            ],
            "edges": [
                {"source":"sample::use_fixture_error","target":"sample::FixtureError","relation":"uses"}
            ]
        }"#,
    )
    .unwrap();
    temp
}

#[test]
fn semantic_index_discovers_nested_cargo_workspace_members() {
    let temp = tempfile::tempdir().expect("temporary workspace");
    let root = temp.path();
    fs::create_dir_all(root.join("examples/minimal/src")).unwrap();
    fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nresolver = \"2\"\nmembers = [\"examples/minimal\"]\n",
    )
    .unwrap();
    fs::write(root.join("Cargo.lock"), "version = 4\n").unwrap();
    fs::write(
        root.join("examples/minimal/Cargo.toml"),
        "[package]\nname = \"nested-example\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .unwrap();
    fs::write(
        root.join("examples/minimal/src/lib.rs"),
        "/// Public integration contract.\npub struct ExampleContract;\n",
    )
    .unwrap();

    let index = build_semantic_index(root).expect("index nested workspace member");
    assert_eq!(index.crate_count, 1);
    assert_eq!(index.file_count, 1);
    assert!(index.symbols.iter().any(|symbol| {
        symbol.name == "ExampleContract" && symbol.crate_name == "nested-example"
    }));
    assert!(
        index
            .symbols
            .iter()
            .all(|symbol| { !std::path::Path::new(&symbol.file_path).is_absolute() })
    );
}

#[test]
fn test_context_config_and_profiles() {
    let root = context_fixture();
    let cfg = load_config(root.path()).expect("failed to load config");
    assert_eq!(cfg.project, "AXVORA");
    assert!(cfg.context.profiles.contains_key("minimal"));
    assert!(cfg.context.profiles.contains_key("balanced"));
    assert!(cfg.context.profiles.contains_key("deep"));

    let balanced = cfg.context.profiles.get("balanced").unwrap();
    assert_eq!(balanced.retrieval_tokens, 8000);
    assert_eq!(balanced.map_lod, 2);
}

#[test]
fn budget_categories_preserve_existing_order() {
    assert_eq!(BudgetCategory::SourceCode as usize, 4);
    assert_eq!(BudgetCategory::ModelOutputReservation as usize, 10);
    assert!(BudgetCategory::AgentMemory < BudgetCategory::ModelOutputReservation);
}

#[test]
fn test_budget_tracker_and_estimation() {
    let profile = ContextProfile {
        retrieval_tokens: 4000,
        source_tokens: 2000,
        docs_tokens: 1000,
        skill_tokens: 500,
        map_lod: 1,
    };
    let mut tracker = BudgetTracker::new("test", &profile);
    assert_eq!(tracker.total_budget, 4000);
    assert_eq!(tracker.remaining(), 4000);

    let test_code = "pub fn execute_transaction() -> Result<(), DatabaseError> { Ok(()) }";
    let tokens = estimate_tokens(test_code);
    assert!(tokens > 0 && tokens < 50);

    tracker.record(BudgetCategory::SourceCode, tokens);
    assert_eq!(tracker.total_used(), tokens);
    assert_eq!(tracker.remaining(), 4000 - tokens);
}

#[test]
fn test_semantic_index_and_repomap() {
    let root = context_fixture();
    let semantic = SemanticIndex::load(root.path())
        .expect("io error")
        .expect("semantic index must exist");

    assert_eq!(semantic.crate_count, 1);
    assert!(semantic.symbol_count >= 3);
    let matches = semantic.search("FixtureError", 5);
    assert!(!matches.is_empty());
    let internal = semantic
        .symbols
        .iter()
        .find(|symbol| symbol.name == "InternalOnly")
        .expect("crate-visible item should be indexed");
    assert!(!internal.is_public);

    let budgets = RepoMapBudgets {
        lod_0_tokens: 600,
        lod_1_tokens: 1800,
        lod_2_tokens: 4500,
        lod_3_tokens: 9000,
    };
    let map_lod0 =
        generate_map(root.path(), &semantic, None, 0, &budgets).expect("map generation failed");
    assert_eq!(map_lod0.lod, 0);
    assert!(map_lod0.content.contains("AXVORA Workspace Map"));

    let map_lod1 =
        generate_map(root.path(), &semantic, None, 1, &budgets).expect("map generation failed");
    assert_eq!(map_lod1.lod, 1);
    assert!(map_lod1.content.contains("Crates & Core Contracts"));
}

#[test]
fn test_doc_index_and_search() {
    let root = context_fixture();
    let doc_idx = DocIndex::load(root.path())
        .expect("io error")
        .expect("doc index must exist");

    assert_eq!(doc_idx.document_count, 1);
    assert!(!doc_idx.sections.is_empty());
    let matches = doc_idx.search("architecture rules", 5);
    assert!(!matches.is_empty());
    assert!(matches.iter().any(|m| m.file_path.contains("architecture")));
}

#[test]
fn test_knowledge_graph_and_impact() {
    let root = context_fixture();
    let cfg = load_config(root.path()).expect("config load failed");
    let graph =
        KnowledgeGraph::load(root.path(), &cfg.graph.graph_path).expect("graph load failed");

    assert_eq!(graph.node_count(), 2);
    assert_eq!(graph.edge_count(), 1);
    let impact = graph.impact_analysis("FixtureError", 2);
    assert!(!impact.matching_roots.is_empty());
    assert_eq!(impact.affected_nodes_count, 1);
}

#[test]
fn test_context_doctor_health() {
    let root = context_fixture();
    let report = run_doctor(root.path()).expect("doctor run failed");
    assert!(report.healthy);
    for name in ["knowledge_graph", "semantic_index"] {
        assert!(
            report
                .items
                .iter()
                .any(|item| item.name == name && item.status == "PASS")
        );
    }
}

#[test]
fn test_benchmarks_and_targets() {
    let root = context_fixture();
    let package_map =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".harness/context/maps/map_lod_2.md");
    let package_map_before = fs::read(&package_map).ok();
    let package_map_modified_before = fs::metadata(&package_map)
        .and_then(|metadata| metadata.modified())
        .ok();

    let report = run_benchmarks(root.path()).expect("benchmarks failed");

    // Measured-report invariants (the previous hardcoded 40%/50% targets
    // encoded fabricated baselines; tiny fixtures cannot meet them by
    // construction, so assert the measurement math instead).
    assert!(report.corpus_file_count > 0);
    assert!(report.corpus_bytes > 0);
    assert!(!report.scenarios.is_empty());
    for scenario in &report.scenarios {
        assert!(scenario.baseline_tokens > 0);
        assert!(scenario.raw_tool_bytes > 0);
        let expected_tokens = (scenario
            .baseline_tokens
            .saturating_sub(scenario.full_pipeline_tokens) as f64)
            / scenario.baseline_tokens as f64
            * 100.0;
        assert!((scenario.token_reduction_pct - expected_tokens).abs() < f64::EPSILON);
        let expected_tool = (scenario
            .raw_tool_bytes
            .saturating_sub(scenario.compressed_tool_bytes) as f64)
            / scenario.raw_tool_bytes as f64
            * 100.0;
        assert!((scenario.tool_bytes_reduction_pct - expected_tool).abs() < f64::EPSILON);
    }
    let expected_target = report.scenarios.iter().all(|s| s.retrieval_hits > 0)
        && report.average_token_reduction_pct >= 40.0
        && report.average_tool_reduction_pct >= 50.0;
    assert_eq!(report.target_met, expected_target);
    assert!(
        root.path()
            .join(".harness/context/maps/map_lod_2.md")
            .is_file()
    );
    assert_eq!(fs::read(&package_map).ok(), package_map_before);
    assert_eq!(
        fs::metadata(&package_map)
            .and_then(|metadata| metadata.modified())
            .ok(),
        package_map_modified_before
    );
}

#[test]
fn test_task_context_assembly() {
    let root = context_fixture();
    let harness = Harness::open(root.path()).expect("failed to open harness");
    axvora_harness::tasks::start(&harness, Some("T-CTX-001")).expect("start fixture task");
    let pkg = assemble_task_context(&harness, Some("T-CTX-001"), Some("balanced"))
        .expect("task context assembly failed");

    assert_eq!(pkg.task_id, "T-CTX-001");
    assert!(pkg.estimated_tokens <= pkg.max_budget);
    assert!(pkg.content.contains("Objective & Invariants"));
    assert!(pkg.content.contains("Acceptance Criteria"));
}

#[test]
fn task_context_enforces_the_selected_budget_for_large_requirements() {
    let root = context_fixture();
    fs::write(
        root.path().join(".harness/requirements.toml"),
        format!(
            "[[requirements]]\nid = \"CTX-001\"\ntitle = \"Context fixture\"\ndescription = \"{}\"\nacceptance = [\"Keep criterion\"]\ngates = [\"security\"]\nimplementation = [\"crates/sample/src\"]\n",
            "large requirement ".repeat(4_000)
        ),
    )
    .expect("write large requirement");
    let harness = Harness::open(root.path()).expect("open fixture");
    let details = assemble_task_context_detailed(&harness, Some("T-CTX-001"), Some("minimal"))
        .expect("assemble bounded context");
    let package = &details.package;
    assert!(package.estimated_tokens <= package.max_budget);
    assert_eq!(package.estimated_tokens, estimate_tokens(&package.content));
    assert!(details.truncated);
    assert!(package.content.contains("Keep criterion"));
    assert!(package.content.contains("Gate: `security`"));
}

#[test]
fn mandatory_context_cannot_be_silently_truncated() {
    let root = context_fixture();
    fs::write(
        root.path().join(".harness/requirements.toml"),
        format!(
            "[[requirements]]\nid = \"CTX-001\"\ntitle = \"Context fixture\"\nacceptance = [\"{}\"]\n",
            "mandatory criterion ".repeat(4_000)
        ),
    )
    .expect("write large criterion");
    let harness = Harness::open(root.path()).expect("open fixture");
    assert!(assemble_task_context(&harness, Some("T-CTX-001"), Some("minimal")).is_err());
}

#[test]
fn token_truncation_respects_dense_words_and_unicode() {
    use axvora_harness::context::budget::truncate_to_tokens;
    for text in ["a b c d e f g h", "é🦀 漢字 🦀 é", "one\ntwo\nthree\n"] {
        for limit in 0..8 {
            let (prefix, _) = truncate_to_tokens(text, limit);
            assert!(text.starts_with(&prefix));
            assert!(estimate_tokens(&prefix) <= limit);
        }
    }
}

#[test]
fn task_context_does_not_overwrite_cached_maps() {
    let root = context_fixture();
    let map = root.path().join(".harness/context/maps/map_lod_1.md");
    fs::write(&map, "existing map").expect("write map");
    let harness = Harness::open(root.path()).expect("open fixture");
    assemble_task_context(&harness, Some("T-CTX-001"), Some("minimal")).expect("assemble context");
    assert_eq!(fs::read_to_string(map).expect("read map"), "existing map");
}
