#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::cell::Cell;
use std::fs;

use axvora_harness::context::embedding::{
    EMBED_BATCH, Embedder, EmbeddingEntry, EmbeddingIndex, EmbeddingSource, build_embedding_index,
    embed_query, embedding_sources, update_index,
};
use axvora_harness::context::{SemanticIndex, SemanticSymbol, SymbolKind};
use axvora_harness::error::Result;

struct FakeEmbedder {
    dims: usize,
}

impl Embedder for FakeEmbedder {
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        Ok(texts.iter().map(|text| vector(text, self.dims)).collect())
    }
}

struct NamedEmbedder {
    model: &'static str,
    dims: usize,
}

impl Embedder for NamedEmbedder {
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        Ok(texts.iter().map(|text| vector(text, self.dims)).collect())
    }

    fn model(&self) -> Option<&str> {
        Some(self.model)
    }
}

struct CountingEmbedder {
    dims: usize,
    inputs: Cell<usize>,
}

impl Embedder for CountingEmbedder {
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        self.inputs.set(self.inputs.get() + texts.len());
        Ok(texts.iter().map(|text| vector(text, self.dims)).collect())
    }
}

struct WrongCount;

impl Embedder for WrongCount {
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        Ok(texts.iter().skip(1).map(|_| vec![1.0]).collect())
    }
}

fn vector(text: &str, dims: usize) -> Vec<f32> {
    let seed = text.bytes().map(u32::from).sum::<u32>() as f32;
    (0..dims).map(|i| seed + i as f32).collect()
}

fn source(file: &str, title: &str, line: usize, text: &str) -> EmbeddingSource {
    EmbeddingSource {
        source: file.into(),
        title: title.into(),
        line_start: line,
        text: text.into(),
    }
}

fn entry(file: &str, title: &str, line: usize) -> EmbeddingEntry {
    EmbeddingEntry {
        source: file.into(),
        title: title.into(),
        line_start: line,
        fingerprint: String::new(),
    }
}

fn symbol() -> SemanticSymbol {
    SemanticSymbol {
        name: "Widget".into(),
        kind: SymbolKind::Struct,
        crate_name: "fixture".into(),
        file_path: "src/lib.rs".into(),
        line_start: 7,
        line_end: 7,
        signature: "pub struct Widget;".into(),
        is_public: true,
        feature_gate: None,
        doc_summary: Some("A widget.".into()),
        dependencies: Vec::new(),
    }
}

fn fixture_sources() -> Vec<EmbeddingSource> {
    (0..EMBED_BATCH + 2)
        .map(|i| source("a.rs", &format!("sym{i}"), i, &format!("text {i}")))
        .collect()
}

#[test]
fn builds_batched_index_and_round_trips() {
    let sources = fixture_sources();
    let index = build_embedding_index(&FakeEmbedder { dims: 4 }, "fake", &sources).unwrap();
    assert_eq!(index.len(), sources.len());
    assert_eq!(index.dimensions, 4);
    assert!(!index.generated_at.is_empty());
    assert_eq!(index.vector(0).unwrap().len(), 4);
    assert!(index.vector(index.len()).is_none());
    assert_eq!(index.vector_bytes(), sources.len() * 4 * 4);

    let dir = tempfile::tempdir().unwrap();
    index.save(dir.path()).unwrap();
    let loaded = EmbeddingIndex::load(dir.path()).unwrap().unwrap();
    assert_eq!(loaded.entries, index.entries);
    assert_eq!(loaded.dimensions, index.dimensions);
    assert_eq!(loaded.vector(0), index.vector(0));
    assert_eq!(loaded.file_count(), 1);
}

#[test]
fn rejects_wrong_vector_count() {
    let sources = vec![
        source("a.rs", "a", 1, "text"),
        source("a.rs", "b", 2, "text"),
    ];
    assert!(build_embedding_index(&WrongCount, "fake", &sources).is_err());
}

#[test]
fn push_rejects_inconsistent_dimensions() {
    let mut index = EmbeddingIndex::default();
    index.push(entry("a", "a", 1), vec![1.0, 0.0]).unwrap();
    assert!(index.push(entry("a", "b", 2), vec![1.0]).is_err());
    assert!(index.push(entry("a", "c", 3), vec![f32::NAN, 0.0]).is_err());
}

#[test]
fn normalized_scores_rank_aligned_vectors() {
    let mut index = EmbeddingIndex::default();
    index.push(entry("a", "near", 1), vec![1.0, 0.0]).unwrap();
    index.push(entry("a", "far", 2), vec![0.0, 1.0]).unwrap();
    let scores = index.normalized_scores(&[2.0, 0.0]);
    assert_eq!(scores.get(&("a".into(), "near".into(), 1)), Some(&1.0));
    assert!(scores[&("a".into(), "far".into(), 2)] < 0.01);
    assert!(index.normalized_scores(&[1.0, 0.0, 0.0]).is_empty());
}

#[test]
fn zero_query_has_no_scores() {
    let mut index = EmbeddingIndex::default();
    index.push(entry("a", "b", 1), vec![1.0, 0.0]).unwrap();
    assert!(index.normalized_scores(&[0.0, 0.0]).is_empty());
}

#[test]
fn query_embedding_is_validated_against_model_and_dimensions() {
    let mut index = EmbeddingIndex::default();
    index.push(entry("a", "b", 1), vec![1.0, 0.0, 0.0]).unwrap();
    index.model = "qwen".into();
    let query = embed_query(&FakeEmbedder { dims: 3 }, "widget", &index).unwrap();
    assert_eq!(query.len(), 3);
    assert!(embed_query(&FakeEmbedder { dims: 2 }, "widget", &index).is_err());
    assert!(
        embed_query(
            &NamedEmbedder {
                model: "other",
                dims: 3
            },
            "widget",
            &index
        )
        .is_err()
    );
    assert!(
        embed_query(
            &NamedEmbedder {
                model: "qwen",
                dims: 3
            },
            "widget",
            &index
        )
        .is_ok()
    );
}

#[test]
fn sources_deduplicate_and_truncate() {
    let semantic = SemanticIndex {
        symbols: vec![symbol()],
        ..Default::default()
    };
    let sources = embedding_sources(Some(&semantic), None, 2000);
    assert_eq!(sources.len(), 1);
    assert!(sources[0].text.contains("Widget"));
    assert!(sources[0].text.contains("A widget."));
    assert_eq!(sources[0].key(), ("src/lib.rs".into(), "Widget".into(), 7));
    let short = embedding_sources(Some(&semantic), None, 4);
    assert_eq!(short[0].text.chars().count(), 4);
}

#[test]
fn incremental_update_reuses_unchanged_vectors() {
    let sources = fixture_sources();
    let counter = CountingEmbedder {
        dims: 3,
        inputs: Cell::new(0),
    };
    let first = update_index(&counter, "fake", &sources, None).unwrap();
    assert_eq!(first.embedded, sources.len());
    assert_eq!(counter.inputs.get(), sources.len());

    let second = update_index(&counter, "fake", &sources, Some(&first.index)).unwrap();
    assert_eq!(
        (second.reused, second.embedded, second.removed),
        (sources.len(), 0, 0)
    );
    assert!(!second.changed());
    assert_eq!(counter.inputs.get(), sources.len(), "no new embed calls");

    let mut changed = sources.clone();
    changed[0].text = "different text".into();
    let third = update_index(&counter, "fake", &changed, Some(&first.index)).unwrap();
    assert_eq!(
        (third.reused, third.embedded, third.removed),
        (sources.len() - 1, 1, 0)
    );
    assert!(third.changed());

    let fourth = update_index(&counter, "fake", &changed[1..], Some(&third.index)).unwrap();
    assert_eq!(fourth.removed, 1);
    assert_eq!(fourth.reused, changed.len() - 1);
}

#[test]
fn model_change_rebuilds_everything() {
    let sources = fixture_sources();
    let old = update_index(&FakeEmbedder { dims: 3 }, "old-model", &sources, None).unwrap();
    let update = update_index(
        &FakeEmbedder { dims: 3 },
        "new-model",
        &sources,
        Some(&old.index),
    )
    .unwrap();
    assert!(update.model_changed);
    assert_eq!((update.reused, update.embedded), (0, sources.len()));
    assert_eq!(update.index.model, "new-model");
}

#[test]
fn corrupted_or_truncated_index_is_rejected() {
    let sources = fixture_sources();
    let index = build_embedding_index(&FakeEmbedder { dims: 3 }, "fake", &sources).unwrap();
    let dir = tempfile::tempdir().unwrap();
    index.save(dir.path()).unwrap();
    let path = dir
        .path()
        .join(axvora_harness::context::embedding::EMBEDDING_INDEX_PATH);

    let mut bytes = fs::read(&path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    fs::write(&path, &bytes).unwrap();
    assert!(
        EmbeddingIndex::load(dir.path()).is_err(),
        "corrupted payload"
    );

    fs::write(&path, &bytes[..bytes.len() - 4]).unwrap();
    assert!(
        EmbeddingIndex::load(dir.path()).is_err(),
        "truncated payload"
    );

    fs::write(&path, b"not an index").unwrap();
    assert!(EmbeddingIndex::load(dir.path()).is_err(), "bad magic");
}

#[test]
fn malformed_headers_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir
        .path()
        .join(axvora_harness::context::embedding::EMBEDDING_INDEX_PATH);
    fs::create_dir_all(path.parent().unwrap()).unwrap();

    let mut absurd = b"AXEMB001".to_vec();
    absurd.extend(u32::MAX.to_le_bytes());
    fs::write(&path, &absurd).unwrap();
    assert!(
        EmbeddingIndex::load(dir.path()).is_err(),
        "absurd header length"
    );

    let sources = fixture_sources();
    let index = build_embedding_index(&FakeEmbedder { dims: 3 }, "fake", &sources).unwrap();
    index.save(dir.path()).unwrap();
    let bytes = fs::read(&path).unwrap();
    let patched = String::from_utf8_lossy(&bytes).replacen("\"schema\":1", "\"schema\":9", 1);
    fs::write(&path, patched.as_bytes()).unwrap();
    assert!(
        EmbeddingIndex::load(dir.path()).is_err(),
        "unsupported schema"
    );
}

#[test]
fn chunking_change_reembeds_only_affected_entries() {
    let counter = CountingEmbedder {
        dims: 3,
        inputs: Cell::new(0),
    };
    let before = vec![
        source("a.rs", "A", 1, "abcdefghij"),
        source("a.rs", "B", 2, "klmnop"),
    ];
    let first = update_index(&counter, "fake", &before, None).unwrap();
    let after = vec![
        source("a.rs", "A", 1, "abcdefg"),
        source("a.rs", "B", 2, "klmnop"),
    ];
    let second = update_index(&counter, "fake", &after, Some(&first.index)).unwrap();
    assert_eq!((second.reused, second.embedded, second.removed), (1, 1, 0));
}

#[test]
fn indexes_are_scoped_to_their_root() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let index =
        build_embedding_index(&FakeEmbedder { dims: 2 }, "fake", &fixture_sources()).unwrap();
    index.save(first.path()).unwrap();
    assert!(EmbeddingIndex::load(first.path()).unwrap().is_some());
    assert!(EmbeddingIndex::load(second.path()).unwrap().is_none());
}

#[test]
fn legacy_json_index_is_migrated() {
    let dir = tempfile::tempdir().unwrap();
    let legacy = serde_json::json!({
        "version": 1,
        "generated_at": "2026-01-01T00:00:00Z",
        "model": "legacy-model",
        "dimensions": 2,
        "entries": [
            {"source": "a.rs", "title": "A", "line_start": 1, "vector": [1.0, 0.0]},
            {"source": "a.rs", "title": "B", "line_start": 2, "vector": [0.0, 1.0]}
        ]
    });
    let json_path = dir
        .path()
        .join(axvora_harness::context::embedding::LEGACY_EMBEDDING_INDEX_PATH);
    fs::create_dir_all(json_path.parent().unwrap()).unwrap();
    fs::write(&json_path, legacy.to_string()).unwrap();

    let index = EmbeddingIndex::load(dir.path()).unwrap().unwrap();
    assert_eq!(index.len(), 2);
    assert_eq!(index.model, "legacy-model");
    assert_eq!(index.dimensions, 2);
    assert!(index.entries.iter().all(|e| e.fingerprint.is_empty()));

    index.save(dir.path()).unwrap();
    assert!(
        !json_path.exists(),
        "legacy index removed after binary save"
    );
    let reloaded = EmbeddingIndex::load(dir.path()).unwrap().unwrap();
    assert_eq!(reloaded.vector(1), Some(&[0.0, 1.0][..]));
}
