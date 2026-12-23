//! Retrieval ranking, isolation, and token-budget tests.

mod support;

use std::error::Error;

use axvora_harness::learning::artifact::{
    Actor, ArtifactKind, ArtifactValidation, Effectiveness, KnowledgeArtifact, Provenance,
};
use axvora_harness::learning::model::{LifecycleState, Scope};
use axvora_harness::learning::record::Applicability;
use axvora_harness::learning::retrieval::{RecallQuery, feedback, recall};
use axvora_harness::learning::store::{read_artifacts, write_artifacts};
use axvora_harness::store::{self, Harness};

type TestResult = Result<(), Box<dyn Error>>;

fn artifact(id: &str, scope: Scope, version: &str, state: LifecycleState) -> KnowledgeArtifact {
    KnowledgeArtifact {
        schema: 1,
        id: id.to_owned(),
        kind: ArtifactKind::Fact,
        title: format!("HTTP retry {id}"),
        summary: "bounded retry on timeout".to_owned(),
        content: "Use a bounded retry with backoff for HTTP timeouts.".to_owned(),
        provenance: Provenance {
            experience_ids: vec!["EXP-1".to_owned()],
            source_task: "T-A".to_owned(),
            repository_revision: "abc".to_owned(),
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
fn ranking_excludes_other_projects_and_incompatible_versions()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    axvora_harness::store::init(temp.path())?;
    let h = axvora_harness::store::Harness::open(temp.path())?;
    let mut store = read_artifacts(&h)?;
    store.artifacts = vec![
        artifact(
            "KB-1",
            Scope::project("demo"),
            "1.2",
            LifecycleState::Active,
        ),
        artifact(
            "KB-2",
            Scope::project("other"),
            "1.2",
            LifecycleState::Active,
        ),
        artifact(
            "KB-3",
            Scope::project("demo"),
            "9.0",
            LifecycleState::Active,
        ),
        artifact(
            "KB-4",
            Scope::project("demo"),
            "1.2",
            LifecycleState::Candidate,
        ),
        artifact("KB-5", Scope::Ecosystem, "1.2", LifecycleState::Active),
    ];
    write_artifacts(&h, &mut store)?;
    let report = recall(
        &h,
        &RecallQuery {
            project: Some("demo".to_owned()),
            axvora_version: Some("1.2.0".to_owned()),
            text: "http timeout retry".to_owned(),
            ..RecallQuery::default()
        },
    )?;
    let ids: Vec<&str> = report
        .results
        .iter()
        .map(|result| result.id.as_str())
        .collect();
    assert!(ids.contains(&"KB-1"));
    assert!(ids.contains(&"KB-5"));
    assert!(!ids.contains(&"KB-2"));
    assert!(!ids.contains(&"KB-3"));
    assert!(!ids.contains(&"KB-4"));
    assert_eq!(report.excluded_scope, 1);
    assert_eq!(report.excluded_version, 1);
    assert_eq!(report.excluded_state, 1);
    Ok(())
}

#[test]
fn token_budget_bounds_results() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    axvora_harness::store::init(temp.path())?;
    let h = axvora_harness::store::Harness::open(temp.path())?;
    let mut store = read_artifacts(&h)?;
    store.artifacts = (0..10)
        .map(|index| {
            artifact(
                &format!("KB-{index}"),
                Scope::project("AXVORA"),
                "1.2",
                LifecycleState::Active,
            )
        })
        .collect();
    write_artifacts(&h, &mut store)?;
    let report = recall(
        &h,
        &RecallQuery {
            max_results: Some(10),
            max_tokens: Some(20),
            ..RecallQuery::default()
        },
    )?;
    assert!(report.results.len() < 10);
    assert!(report.tokens <= 20);
    assert!(report.truncated_by_budget);
    Ok(())
}

#[test]
fn self_reported_savings_are_capped_by_the_context_budget() -> TestResult {
    let temp = tempfile::tempdir()?;
    store::init(temp.path())?;
    let h = Harness::open(temp.path())?;
    let mut store = read_artifacts(&h)?;
    store.artifacts.push(artifact(
        "KB-1",
        Scope::project("AXVORA"),
        "1.2",
        LifecycleState::Active,
    ));
    write_artifacts(&h, &mut store)?;
    let message = feedback(&h, "KB-1", true, 1_000_000)?;
    assert!(message.contains("capped"));
    let after = read_artifacts(&h)?;
    let saved = after.by_id("KB-1").map(|a| a.effectiveness.tokens_saved);
    let config = support::load_config_file(&h);
    assert_eq!(saved, Some(config.learning.retrieval_max_tokens as u64));
    Ok(())
}
