//! AXVORA knowledge migration: detection, staleness, contract, targeted patch.

use std::error::Error;

use axvora_harness::learning::artifact::{
    Actor, ArtifactKind, ArtifactValidation, Effectiveness, KnowledgeArtifact, Provenance,
};
use axvora_harness::learning::migration::{
    self, MIGRATION_CONTRACT, MigrationEnvelope, MigrationUpdate,
};
use axvora_harness::learning::model::{ExperienceKind, LifecycleState, Scope};
use axvora_harness::learning::record::{Applicability, Experience};
use axvora_harness::learning::reflect::CandidateArtifact;
use axvora_harness::learning::store::{insert_experience, read_artifacts, write_artifacts};
use axvora_harness::store::{self, Harness};

type TestResult = Result<(), Box<dyn Error>>;

fn harness() -> Result<(tempfile::TempDir, Harness), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    store::init(temp.path())?;
    std::fs::create_dir_all(temp.path().join("src"))?;
    std::fs::write(temp.path().join("src/lib.rs"), "pub fn demo() {}\n")?;
    std::fs::write(
        temp.path().join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"2.0.0\"\nedition = \"2024\"\n\n[features]\ndefault = []\nhttp = []\n\n[lib]\npath = \"src/lib.rs\"\n",
    )?;
    let h = Harness::open(temp.path())?;
    Ok((temp, h))
}

fn experience() -> Experience {
    Experience {
        schema: 1,
        id: "EXP-1".to_owned(),
        kind: ExperienceKind::IntegrationPattern,
        created_at: "2026-01-01T00:00:00Z".to_owned(),
        source_task: "T-A".to_owned(),
        session: None,
        repository_revision: "abc123".to_owned(),
        axvora_version: "1.0.0".to_owned(),
        scope: Scope::project("AXVORA"),
        applicability: Applicability::default(),
        business_requirement: None,
        summary: "old integration".to_owned(),
        selected_capabilities: Vec::new(),
        implementation: Default::default(),
        evidence_ids: vec!["EV-1".to_owned()],
        validation: Default::default(),
        state: LifecycleState::Observed,
        fingerprint: "exp".to_owned(),
        tokens: Default::default(),
        redaction: Default::default(),
    }
}

fn artifact(id: &str, state: LifecycleState, features: &[&str]) -> KnowledgeArtifact {
    KnowledgeArtifact {
        schema: 1,
        id: id.to_owned(),
        kind: ArtifactKind::Fact,
        title: format!("AXVORA HTTP API {id}"),
        summary: "retry policy".to_owned(),
        content: "Retry idempotent calls with bounded backoff.".to_owned(),
        provenance: Provenance {
            experience_ids: vec!["EXP-1".to_owned()],
            source_task: "T-A".to_owned(),
            repository_revision: "abc123".to_owned(),
            axvora_version: "1.0.0".to_owned(),
            evidence_ids: vec!["EV-1".to_owned()],
            created_by: Actor::Agent,
            origin: None,
            license: None,
        },
        applicability: Applicability {
            axvora_versions: vec!["1.0".to_owned()],
            features: features
                .iter()
                .map(|feature| (*feature).to_owned())
                .collect(),
            ..Applicability::default()
        },
        scope: Scope::project("AXVORA"),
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

fn candidate(title: &str) -> CandidateArtifact {
    CandidateArtifact {
        kind: "fact".to_owned(),
        title: title.to_owned(),
        summary: "updated".to_owned(),
        content: "Retry idempotent calls with bounded backoff on AXVORA 2.0.".to_owned(),
        axvora_versions: vec!["2.0".to_owned()],
        required_gates: vec!["test".to_owned()],
        skill: None,
        recipe: None,
    }
}

#[test]
fn detects_version_and_feature_drift_and_applies_targeted_patch() -> TestResult {
    let (temp, h) = harness()?;
    insert_experience(&h, experience())?;
    let mut store = read_artifacts(&h)?;
    store.artifacts.push(artifact(
        "KB-1",
        LifecycleState::Active,
        &["missing-feature"],
    ));
    let mut fresh = artifact("KB-2", LifecycleState::Active, &["http"]);
    fresh.provenance.axvora_version = "2.0.0".to_owned();
    fresh.applicability.axvora_versions = vec!["2.0".to_owned()];
    store.artifacts.push(fresh);
    write_artifacts(&h, &mut store)?;

    let report = migration::detect(&h, Some("2.0.0".to_owned()), true)?;
    assert_eq!(report.contract["contract"], MIGRATION_CONTRACT);
    let affected = report
        .affected
        .iter()
        .find(|entry| entry.id == "KB-1")
        .ok_or("KB-1 not affected")?;
    assert!(
        affected
            .reasons
            .iter()
            .any(|reason| reason.contains("do not match"))
    );
    assert!(
        affected
            .reasons
            .iter()
            .any(|reason| reason.contains("missing-feature"))
    );
    assert!(report.marked_stale.contains(&"KB-1".to_owned()));
    let after_detect = read_artifacts(&h)?;
    assert_eq!(
        after_detect.by_id("KB-1").map(|artifact| artifact.state),
        Some(LifecycleState::Stale)
    );

    let envelope = MigrationEnvelope {
        updates: vec![
            MigrationUpdate {
                artifact_id: "KB-1".to_owned(),
                rationale: "AXVORA 2.0 renamed the retry helper".to_owned(),
                candidate: candidate("AXVORA 2.0 HTTP retry"),
            },
            MigrationUpdate {
                artifact_id: "KB-2".to_owned(),
                rationale: "not stale".to_owned(),
                candidate: candidate("should be skipped"),
            },
        ],
    };
    let path = temp.path().join("migration.json");
    std::fs::write(&path, serde_json::to_vec_pretty(&envelope)?)?;
    let applied = migration::apply(&h, &path)?;
    assert_eq!(applied.updated, vec!["KB-1".to_owned()]);
    assert!(applied.skipped.iter().any(|skip| skip.contains("KB-2")));
    let after = read_artifacts(&h)?;
    let updated = after.by_id("KB-1").ok_or("KB-1 missing")?;
    assert_eq!(updated.state, LifecycleState::Candidate);
    assert_eq!(updated.revision, 3);
    assert_eq!(updated.provenance.source_task, "T-A");
    assert_eq!(updated.provenance.evidence_ids, vec!["EV-1".to_owned()]);
    assert!(updated.approval.is_none());
    assert_eq!(
        updated.applicability.axvora_versions,
        vec!["2.0".to_owned()]
    );
    Ok(())
}
