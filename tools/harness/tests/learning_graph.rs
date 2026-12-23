//! Learning graph rendering and pin protection.

use std::error::Error;

use axvora_harness::learning::artifact::{
    Actor, ArtifactKind, ArtifactValidation, Effectiveness, KnowledgeArtifact, Provenance,
};
use axvora_harness::learning::curate;
use axvora_harness::learning::curator::CuratorOptions;
use axvora_harness::learning::learning_graph::build;
use axvora_harness::learning::model::{ExperienceKind, LifecycleState, Scope};
use axvora_harness::learning::pins;
use axvora_harness::learning::record::{Applicability, Experience};
use axvora_harness::learning::store::{insert_experience, read_artifacts, write_artifacts};
use axvora_harness::store::{self, Harness};

type TestResult = Result<(), Box<dyn Error>>;

fn harness() -> Result<(tempfile::TempDir, Harness), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    store::init(temp.path())?;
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
        summary: "verified HTTP integration".to_owned(),
        selected_capabilities: vec!["http".to_owned()],
        implementation: Default::default(),
        evidence_ids: vec!["EV-1".to_owned()],
        validation: Default::default(),
        state: LifecycleState::Observed,
        fingerprint: "exp".to_owned(),
        tokens: Default::default(),
        redaction: Default::default(),
    }
}

fn artifact() -> KnowledgeArtifact {
    KnowledgeArtifact {
        schema: 1,
        id: "KB-1".to_owned(),
        kind: ArtifactKind::Fact,
        title: "AXVORA HTTP retry".to_owned(),
        summary: "bounded retry".to_owned(),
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
            capability_ids: vec!["http".to_owned()],
            ..Applicability::default()
        },
        scope: Scope::project("AXVORA"),
        state: LifecycleState::Active,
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
        fingerprint: "kb".to_owned(),
        skill: None,
        recipe: None,
    }
}

#[test]
fn graph_links_artifacts_experiences_and_capabilities_and_pins_protect_knowledge() -> TestResult {
    let (_temp, h) = harness()?;
    insert_experience(&h, experience())?;
    let mut store = read_artifacts(&h)?;
    store.artifacts.push(artifact());
    write_artifacts(&h, &mut store)?;
    assert!(pins::set(&h, "KB-1", true)?);

    let graph = build(&h)?;
    let node = graph
        .nodes
        .iter()
        .find(|node| node.id == "KB-1")
        .ok_or("artifact node missing")?;
    assert!(node.pinned);
    assert!(graph.nodes.iter().any(|node| node.id == "EXP-1"));
    assert!(graph.nodes.iter().any(|node| node.id == "cap:http"));
    assert!(
        graph
            .edges
            .iter()
            .any(|edge| edge.relation == "derived_from" && edge.to == "EXP-1")
    );
    assert!(
        graph
            .edges
            .iter()
            .any(|edge| edge.relation == "applies_to" && edge.to == "cap:http")
    );
    let mermaid = axvora_harness::learning::learning_graph::render_mermaid(&graph);
    assert!(mermaid.starts_with("graph LR"));
    assert!(mermaid.contains("KB_1"));

    let options = |now: &str| CuratorOptions {
        dry_run: false,
        current_version: Some("2.0.0".to_owned()),
        now: Some(now.to_owned()),
    };
    let report = curate(&h, options("2026-01-05T00:00:00Z"))?;
    assert!(report.stale >= 1, "{report:?}");
    let after = read_artifacts(&h)?;
    assert_eq!(
        after.by_id("KB-1").map(|artifact| artifact.state),
        Some(LifecycleState::Stale)
    );

    // A pin protects maintenance (archive/retention), never safety checks.
    pins::set(&h, "KB-1", true)?;
    let mut store = read_artifacts(&h)?;
    if let Some(artifact) = store.by_id_mut("KB-1") {
        artifact.updated_at = "2020-01-01T00:00:00Z".to_owned();
    }
    write_artifacts(&h, &mut store)?;
    let report = curate(&h, options("2026-06-01T00:00:00Z"))?;
    assert_eq!(report.archived, 0);
    assert_eq!(
        read_artifacts(&h)?
            .by_id("KB-1")
            .map(|artifact| artifact.state),
        Some(LifecycleState::Stale)
    );

    assert!(pins::set(&h, "KB-1", false)?);
    let report = curate(&h, options("2026-06-01T00:00:00Z"))?;
    assert!(report.archived >= 1);
    assert_eq!(
        read_artifacts(&h)?
            .by_id("KB-1")
            .map(|artifact| artifact.state),
        Some(LifecycleState::Archived)
    );
    Ok(())
}
