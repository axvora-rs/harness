//! Reproducible local benchmarks for the learning subsystem. No model calls.
//! Run with `cargo test --test learning_bench -- --nocapture`.

use std::error::Error;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use axvora_harness::context::budget::estimate_tokens;
use axvora_harness::learning::artifact::{
    Actor, ArtifactKind, ArtifactValidation, Effectiveness, KnowledgeArtifact, Provenance,
};
use axvora_harness::learning::curator::{CuratorOptions, run as curate};
use axvora_harness::learning::experience::ExperienceInput;
use axvora_harness::learning::model::{ExperienceKind, LifecycleState, Scope};
use axvora_harness::learning::pack::{self, ExportOptions, ImportOptions};
use axvora_harness::learning::record::{Applicability, Experience};
use axvora_harness::learning::retrieval::{RecallQuery, recall};
use axvora_harness::learning::store::{insert_artifacts, insert_experience, read_artifacts};
use axvora_harness::learning::{self};
use axvora_harness::store::{self, Harness};

type TestResult = Result<(), Box<dyn Error>>;

fn harness() -> Result<(tempfile::TempDir, Harness), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    store::init(temp.path())?;
    let h = Harness::open(temp.path())?;
    Ok((temp, h))
}

fn artifact(index: usize, tag: &str) -> KnowledgeArtifact {
    KnowledgeArtifact {
        schema: 1,
        id: format!("KB-{index}"),
        kind: ArtifactKind::Fact,
        title: format!("integration number{index}"),
        summary: format!("Reusable {tag} integration guidance"),
        content: format!(
            "Use the AXVORA {tag} client with bounded retries and explicit timeouts. Pattern {index}."
        ),
        provenance: Provenance {
            experience_ids: vec!["EXP-1".to_owned()],
            source_task: "T-A".to_owned(),
            repository_revision: "abc123".to_owned(),
            axvora_version: "1.2.0".to_owned(),
            evidence_ids: vec!["EV-0".to_owned()],
            created_by: Actor::Agent,
            origin: None,
            license: None,
        },
        applicability: Applicability {
            axvora_versions: vec!["1.2".to_owned()],
            tags: vec![tag.to_owned()],
            capability_ids: vec![tag.to_owned()],
            ..Applicability::default()
        },
        scope: Scope::project("AXVORA"),
        state: LifecycleState::Active,
        revision: 1,
        created_at: "2026-01-01T00:00:00Z".to_owned(),
        updated_at: "2026-01-01T00:00:00Z".to_owned(),
        supersedes: Vec::new(),
        superseded_by: None,
        validation: ArtifactValidation {
            compilation: Some(true),
            tests: Some(true),
            security: Some(true),
            architecture: Some(true),
            required_gates: vec!["test".to_owned()],
            validated_at: Some("2026-01-01T00:00:00Z".to_owned()),
            ..ArtifactValidation::default()
        },
        approval: None,
        effectiveness: Effectiveness::default(),
        quarantine: None,
        revalidate_after: None,
        expires_at: None,
        fingerprint: format!("fp-{index}"),
        skill: None,
        recipe: None,
    }
}

fn storage_bytes(root: &Path) -> u64 {
    let mut total = 0_u64;
    let mut pending = vec![root.join(".harness/learning")];
    while let Some(directory) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => pending.push(path),
                Ok(_) => {
                    total = total.saturating_add(entry.metadata().map(|m| m.len()).unwrap_or(0))
                }
                Err(_) => {}
            }
        }
    }
    total
}

fn rss_kb() -> Option<u64> {
    let output = Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .ok()?;
    String::from_utf8_lossy(&output.stdout).trim().parse().ok()
}

#[test]
fn learning_pipeline_is_bounded_and_measured() -> TestResult {
    let (_temp, h) = harness()?;
    let rss_before = rss_kb();
    let storage_before = storage_bytes(h.root());

    let started = Instant::now();
    for index in 0..100 {
        learning::record(
            &h,
            ExperienceInput {
                kind: ExperienceKind::IntegrationPattern,
                source_task: Some("T-A".to_owned()),
                summary: format!("AXVORA integration experience number {index}"),
                axvora_version: Some("1.2.0".to_owned()),
                repository_revision: Some("abc123".to_owned()),
                evidence_ids: vec!["EV-0".to_owned()],
                selected_capabilities: vec!["http".to_owned()],
                ..ExperienceInput::default()
            },
        )?;
    }
    let record_elapsed = started.elapsed();

    insert_experience(
        &h,
        Experience {
            schema: 1,
            id: "EXP-1".to_owned(),
            kind: ExperienceKind::IntegrationPattern,
            created_at: "2026-01-01T00:00:00Z".to_owned(),
            source_task: "T-A".to_owned(),
            session: None,
            repository_revision: "abc123".to_owned(),
            axvora_version: "1.2.0".to_owned(),
            scope: Scope::project("AXVORA"),
            applicability: Applicability::default(),
            business_requirement: None,
            summary: "benchmark source experience".to_owned(),
            selected_capabilities: vec!["http".to_owned()],
            implementation: Default::default(),
            evidence_ids: vec!["EV-0".to_owned()],
            validation: Default::default(),
            state: LifecycleState::Observed,
            fingerprint: "bench-exp".to_owned(),
            tokens: Default::default(),
            redaction: Default::default(),
        },
    )?;
    let started = Instant::now();
    insert_artifacts(
        &h,
        (0..200)
            .map(|index| artifact(index, &format!("needle-{index}")))
            .collect(),
    )?;
    let insert_elapsed = started.elapsed();
    assert_eq!(read_artifacts(&h)?.artifacts.len(), 200);

    let mut relevant_ranks = Vec::new();
    let started = Instant::now();
    for index in 0..100 {
        let tag = format!("needle-{index}");
        let report = recall(
            &h,
            &RecallQuery {
                tags: vec![tag.clone()],
                capability_ids: vec![tag.clone()],
                text: tag.clone(),
                axvora_version: Some("1.2.0".to_owned()),
                max_results: Some(5),
                ..RecallQuery::default()
            },
        )?;
        if let Some(rank) = report
            .results
            .iter()
            .position(|result| result.id == format!("KB-{index}"))
        {
            relevant_ranks.push(1.0 / (rank as f64 + 1.0));
        }
    }
    let recall_elapsed = started.elapsed();
    let mrr = relevant_ranks.iter().sum::<f64>() / relevant_ranks.len().max(1) as f64;

    let started = Instant::now();
    let report = curate(
        &h,
        CuratorOptions {
            dry_run: false,
            current_version: Some("1.2.0".to_owned()),
            now: Some("2026-01-15T00:00:00Z".to_owned()),
        },
    )?;
    let curator_elapsed = started.elapsed();
    assert_eq!(report.checked, 200);

    let pack_path = h.root().join("knowledge.pack.json");
    let started = Instant::now();
    let summary = pack::export(&h, &pack_path, ExportOptions::default())?;
    let export_elapsed = started.elapsed();
    let started = Instant::now();
    let validation = pack::validate(&h, &pack_path, false)?;
    let validate_elapsed = started.elapsed();
    assert_eq!(validation.artifacts, summary.artifacts);

    let (_target_temp, target) = harness()?;
    let started = Instant::now();
    let imported = pack::import(&target, &pack_path, ImportOptions::default())?;
    let import_elapsed = started.elapsed();
    assert_eq!(imported.imported.len(), summary.artifacts);

    let snapshot = read_artifacts(&h)?;
    let metadata = recall(
        &h,
        &RecallQuery {
            tags: vec!["needle-1".to_owned()],
            axvora_version: Some("1.2.0".to_owned()),
            max_results: Some(5),
            ..RecallQuery::default()
        },
    )?;
    let metadata_tokens = metadata.tokens;
    let full_tokens: usize = metadata
        .results
        .iter()
        .filter_map(|result| snapshot.by_id(&result.id))
        .map(|artifact| estimate_tokens(&artifact.content))
        .sum();

    let record_one = |h: &Harness,
                      label: &str|
     -> std::result::Result<(), axvora_harness::error::HarnessError> {
        learning::record(
            h,
            ExperienceInput {
                kind: ExperienceKind::ExplicitRequest,
                source_task: Some("T-LOCK".to_owned()),
                summary: format!("lock contention {label}"),
                axvora_version: Some("1.2.0".to_owned()),
                repository_revision: Some("abc123".to_owned()),
                ..ExperienceInput::default()
            },
        )?;
        Ok(())
    };
    let started = Instant::now();
    for index in 0..12 {
        record_one(&h, &format!("sequential-{index}"))?;
    }
    let sequential = started.elapsed();
    let started = Instant::now();
    let mut handles = Vec::new();
    for worker in 0..3 {
        let root = h.root().to_path_buf();
        handles.push(std::thread::spawn(
            move || -> std::result::Result<(), axvora_harness::error::HarnessError> {
                let h = Harness::open(&root)?;
                for item in 0..4 {
                    record_one(&h, &format!("worker-{worker}-{item}"))?;
                }
                Ok(())
            },
        ));
    }
    for handle in handles {
        let outcome = handle.join().unwrap_or_else(|_| {
            Err(axvora_harness::error::HarnessError::State(
                "benchmark worker panicked".to_owned(),
            ))
        });
        outcome?;
    }
    let concurrent = started.elapsed();
    let storage_after = storage_bytes(h.root());
    let rss_after = rss_kb();

    println!("learning benchmark (debug build)");
    println!("  record 100 experiences: {record_elapsed:?}");
    println!("  batch insert 200 artifacts: {insert_elapsed:?}");
    println!("  100 recalls over 200 artifacts: {recall_elapsed:?} (MRR {mrr:.3})");
    println!(
        "  curator 200 artifacts: {curator_elapsed:?} (stale {}, merged {})",
        report.stale, report.duplicates_merged
    );
    println!(
        "  pack export {} artifacts: {export_elapsed:?}",
        summary.artifacts
    );
    println!("  pack validate: {validate_elapsed:?}");
    println!(
        "  pack import {}: {import_elapsed:?}",
        imported.imported.len()
    );
    println!(
        "  context overhead: {metadata_tokens} metadata tok for 5 hits vs {full_tokens} full-content tok"
    );
    println!("  lock contention: 12 sequential {sequential:?}, 12 concurrent {concurrent:?}");
    println!(
        "  storage growth: {} bytes",
        storage_after.saturating_sub(storage_before)
    );
    if let (Some(before), Some(after)) = (rss_before, rss_after) {
        println!("  RSS: {before} KiB -> {after} KiB");
    } else {
        println!("  RSS: unavailable on this platform");
    }
    assert!(record_elapsed < Duration::from_secs(120));
    assert!(recall_elapsed < Duration::from_secs(120));
    assert!(curator_elapsed < Duration::from_secs(120));
    assert!(import_elapsed < Duration::from_secs(120));
    Ok(())
}
