//! Portable knowledge pack export, validation, import, isolation, and rollback.

use std::error::Error;

use axvora_harness::learning::artifact::{
    Actor, ArtifactKind, ArtifactValidation, Effectiveness, KnowledgeArtifact, Provenance,
};
use axvora_harness::learning::model::{LifecycleState, Scope};
use axvora_harness::learning::pack::{self, ExportOptions, ImportOptions};
use axvora_harness::learning::pack_ledger;
use axvora_harness::learning::record::Applicability;
use axvora_harness::learning::store::{read_artifacts, write_artifacts};
use axvora_harness::store::{self, Harness};
use tempfile::TempDir;

type TestResult = Result<(), Box<dyn Error>>;

fn harness(project: &str) -> Result<(TempDir, Harness), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    store::init(temp.path())?;
    if project != "AXVORA" {
        let path = temp.path().join(".harness/config.toml");
        let config = std::fs::read_to_string(&path)?
            .replace("project = \"AXVORA\"", &format!("project = \"{project}\""));
        std::fs::write(&path, config)?;
    }
    let h = Harness::open(temp.path())?;
    Ok((temp, h))
}

fn artifact(id: &str, scope: Scope, version: &str, state: LifecycleState) -> KnowledgeArtifact {
    KnowledgeArtifact {
        schema: 1,
        id: id.to_owned(),
        kind: ArtifactKind::Fact,
        title: "Retry idempotent AXVORA calls".to_owned(),
        summary: "bounded retry".to_owned(),
        content: "Retry only idempotent AXVORA calls with bounded backoff.".to_owned(),
        provenance: Provenance {
            experience_ids: vec!["EXP-1".to_owned()],
            source_task: "T-A".to_owned(),
            repository_revision: "abc123".to_owned(),
            axvora_version: version.to_owned(),
            evidence_ids: vec!["EV-1".to_owned()],
            created_by: Actor::Agent,
            origin: None,
            license: None,
        },
        applicability: Applicability {
            axvora_versions: vec![version.to_owned()],
            tags: vec!["http".to_owned()],
            ..Applicability::default()
        },
        scope,
        state,
        revision: 1,
        created_at: "2026-01-01T00:00:00Z".to_owned(),
        updated_at: "2026-01-01T00:00:00Z".to_owned(),
        supersedes: Vec::new(),
        superseded_by: None,
        validation: ArtifactValidation::default(),
        approval: None,
        effectiveness: Effectiveness::default(),
        quarantine: None,
        revalidate_after: None,
        expires_at: None,
        fingerprint: id.to_owned(),
        skill: None,
        recipe: None,
    }
}

#[test]
fn pack_round_trip_stages_knowledge_and_rolls_back() -> TestResult {
    let (source_temp, source) = harness("AXVORA")?;
    let mut store = read_artifacts(&source)?;
    store.artifacts.push(artifact(
        "KB-1",
        Scope::project("AXVORA"),
        "1.2.0",
        LifecycleState::Active,
    ));
    write_artifacts(&source, &mut store)?;
    let pack_path = source_temp.path().join("knowledge.pack.json");
    let summary = pack::export(&source, &pack_path, ExportOptions::default())?;
    assert_eq!(summary.artifacts, 1);
    let validation = pack::validate(&source, &pack_path, true)?;
    assert_eq!(validation.compatible_artifacts, 1);

    let (_target_temp, target) = harness("AXVORA")?;
    let _ = &target;
    let imported = pack::import(&target, &pack_path, ImportOptions::default())?;
    assert_eq!(imported.imported.len(), 1);
    assert!(imported.stale.is_empty());
    let staged = read_artifacts(&target)?;
    let first = staged
        .artifacts
        .first()
        .ok_or("missing imported artifact")?;
    assert_eq!(first.state, LifecycleState::Candidate);
    assert!(first.approval.is_none());
    assert!(first.validation.validated_at.is_none());
    assert_eq!(first.provenance.source_task, "T-A");

    let message = pack_ledger::rollback(&target, &imported.pack_id)?;
    assert!(message.contains("1 artifacts rejected"));
    let after = read_artifacts(&target)?;
    assert_eq!(
        after.artifacts.first().map(|artifact| artifact.state),
        Some(LifecycleState::Rejected)
    );
    Ok(())
}

#[test]
fn tampered_and_foreign_project_packs_are_refused() -> TestResult {
    let (source_temp, source) = harness("AXVORA")?;
    let mut store = read_artifacts(&source)?;
    store.artifacts.push(artifact(
        "KB-1",
        Scope::project("AXVORA"),
        "1.2.0",
        LifecycleState::Active,
    ));
    write_artifacts(&source, &mut store)?;
    let pack_path = source_temp.path().join("knowledge.pack.json");
    pack::export(&source, &pack_path, ExportOptions::default())?;

    let (_other_temp, other) = harness("other")?;
    assert!(pack::import(&other, &pack_path, ImportOptions::default()).is_err());

    let text = std::fs::read_to_string(&pack_path)?;
    let mut value: serde_json::Value = serde_json::from_str(&text)?;
    value["artifacts"][0]["title"] = serde_json::json!("tampered");
    std::fs::write(&pack_path, serde_json::to_vec_pretty(&value)?)?;
    assert!(pack::validate(&source, &pack_path, false).is_err());
    Ok(())
}

#[test]
fn incompatible_packs_require_explicit_opt_in_and_stage_stale() -> TestResult {
    let (source_temp, source) = harness("AXVORA")?;
    let mut store = read_artifacts(&source)?;
    store.artifacts.push(artifact(
        "KB-1",
        Scope::project("AXVORA"),
        "1.2.0",
        LifecycleState::Active,
    ));
    write_artifacts(&source, &mut store)?;
    let pack_path = source_temp.path().join("knowledge.pack.json");
    pack::export(&source, &pack_path, ExportOptions::default())?;

    let (target_temp, _target) = harness("AXVORA")?;
    std::fs::write(
        target_temp.path().join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"2.0.0\"\n",
    )?;
    let target = Harness::open(target_temp.path())?;
    assert!(pack::import(&target, &pack_path, ImportOptions::default()).is_err());
    let imported = pack::import(
        &target,
        &pack_path,
        ImportOptions {
            dry_run: false,
            allow_incompatible: true,
        },
    )?;
    assert_eq!(imported.stale.len(), 1);
    let staged = read_artifacts(&target)?;
    assert_eq!(
        staged.artifacts.first().map(|artifact| artifact.state),
        Some(LifecycleState::Stale)
    );
    Ok(())
}

#[test]
fn project_knowledge_cannot_be_exported_as_ecosystem_knowledge() -> TestResult {
    let (temp, h) = harness("AXVORA")?;
    let mut store = read_artifacts(&h)?;
    store.artifacts.push(artifact(
        "KB-1",
        Scope::project("AXVORA"),
        "1.2.0",
        LifecycleState::Active,
    ));
    write_artifacts(&h, &mut store)?;
    let result = pack::export(
        &h,
        &temp.path().join("ecosystem.pack.json"),
        ExportOptions {
            ecosystem: true,
            ..ExportOptions::default()
        },
    );
    assert!(result.is_err());
    Ok(())
}
