//! Cross-session collaboration: messaging, intents, leases, knowledge share,
//! handoff release, and bounded mailboxes.

use std::error::Error;

use axvora_harness::collaboration::{coordination, knowledge, messaging};
use axvora_harness::learning::artifact::{
    Actor, ArtifactKind, ArtifactValidation, Effectiveness, KnowledgeArtifact, Provenance,
};
use axvora_harness::learning::model::{LifecycleState, Scope};
use axvora_harness::learning::record::Applicability;
use axvora_harness::learning::store::{read_artifacts, write_artifacts};
use axvora_harness::model::{MessageKind, Recipient};
use axvora_harness::store::{self, Harness};
use axvora_harness::tasks;

type TestResult = Result<(), Box<dyn Error>>;

fn project() -> Result<(tempfile::TempDir, Harness, Harness), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    store::init(temp.path())?;
    let alpha = Harness::open(temp.path())?;
    let beta = Harness::open(temp.path())?;
    alpha.ensure_session(Some("alpha"))?;
    beta.ensure_session(Some("beta"))?;
    Ok((temp, alpha, beta))
}

fn artifact(id: &str, state: LifecycleState) -> KnowledgeArtifact {
    KnowledgeArtifact {
        schema: 1,
        id: id.to_owned(),
        kind: ArtifactKind::Fact,
        title: "AXVORA retry pattern".to_owned(),
        summary: "bounded retry".to_owned(),
        content: "Retry idempotent AXVORA calls with bounded backoff.".to_owned(),
        provenance: Provenance {
            experience_ids: vec!["EXP-1".to_owned()],
            source_task: "T-A".to_owned(),
            repository_revision: "abc123".to_owned(),
            axvora_version: "1.2.0".to_owned(),
            evidence_ids: vec!["EV-1".to_owned()],
            created_by: Actor::Agent,
            origin: None,
            license: None,
        },
        applicability: Applicability {
            axvora_versions: vec!["1.2".to_owned()],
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

#[test]
fn broadcast_mail_is_excluded_from_the_sender_and_ack_removes_it() -> TestResult {
    let (_temp, alpha, beta) = project()?;
    let id = messaging::send(
        &alpha,
        Recipient::Broadcast,
        MessageKind::Note,
        "kickoff",
        "Starting the customer module.",
        None,
        Vec::new(),
    )?;
    assert!(
        messaging::inbox(&beta, false, false)?
            .iter()
            .any(|entry| entry.message.id == id)
    );
    assert!(messaging::inbox(&alpha, false, false)?.is_empty());
    let acked = messaging::inbox(&beta, false, true)?;
    assert_eq!(acked.len(), 1);
    assert!(messaging::inbox(&beta, false, false)?.is_empty());
    Ok(())
}

#[test]
fn intents_block_duplicate_work_and_handoff_releases_them() -> TestResult {
    let (_temp, alpha, beta) = project()?;
    let first = coordination::announce(
        &alpha,
        "implement customer management CRUD",
        None,
        None,
        false,
    )?;
    let blocked = coordination::announce(
        &beta,
        "implement customer management CRUD endpoints",
        None,
        None,
        false,
    );
    assert!(blocked.is_err());
    let forced = coordination::announce(
        &beta,
        "implement customer management CRUD endpoints",
        None,
        None,
        true,
    )?;
    assert!(!forced.overlaps.is_empty());
    coordination::release_intent(&alpha, Some(&first.intent_id))?;
    assert!(
        coordination::announce(&beta, "implement contract management", None, None, false).is_ok()
    );
    let intent = coordination::announce(&alpha, "document the customer API", None, None, false)?;
    alpha.write_handoff(&[])?;
    let snapshot = beta.snapshot()?;
    let released = snapshot
        .state
        .collaboration
        .intents
        .iter()
        .find(|entry| entry.id == intent.intent_id);
    assert!(
        released
            .and_then(|entry| entry.released_at.as_ref())
            .is_some()
    );
    Ok(())
}

#[test]
fn task_lease_blocks_a_peer_until_released() -> TestResult {
    let (temp, alpha, beta) = project()?;
    std::fs::write(
        temp.path().join(".harness/requirements.toml"),
        "[[requirements]]\nid = \"A\"\ntitle = \"A\"\nimplementation = [\".\"]\nrequired_level = \"unit\"\n",
    )?;
    tasks::sync(&alpha)?;
    coordination::claim(&alpha, "T-A")?;
    assert!(coordination::claim(&beta, "T-A").is_err());
    coordination::release_task(&alpha, "T-A")?;
    assert_eq!(coordination::claim(&beta, "T-A")?.task, "T-A");
    Ok(())
}

#[test]
fn knowledge_share_requires_active_visible_knowledge_and_does_not_mutate_it() -> TestResult {
    let (_temp, alpha, beta) = project()?;
    let mut store = read_artifacts(&alpha)?;
    store
        .artifacts
        .push(artifact("KB-1", LifecycleState::Active));
    store
        .artifacts
        .push(artifact("KB-2", LifecycleState::Candidate));
    write_artifacts(&alpha, &mut store)?;
    let before = read_artifacts(&alpha)?.by_id("KB-1").cloned();

    let id = knowledge::share(
        &alpha,
        Recipient::Broadcast,
        vec!["KB-1".to_owned()],
        "Reuse this",
    )?;
    assert!(messaging::inbox(&beta, false, false)?.iter().any(
        |entry| entry.message.id == id && entry.message.artifact_ids == vec!["KB-1".to_owned()]
    ));
    assert!(knowledge::share(&alpha, Recipient::Broadcast, vec!["KB-2".to_owned()], "").is_err());
    assert_eq!(read_artifacts(&alpha)?.by_id("KB-1"), before.as_ref());
    Ok(())
}

#[test]
fn mailbox_records_stay_bounded() -> TestResult {
    let temp = tempfile::tempdir()?;
    store::init(temp.path())?;
    let config_path = temp.path().join(".harness/config.toml");
    let config =
        std::fs::read_to_string(&config_path)?.replace("max_records = 500", "max_records = 3");
    std::fs::write(&config_path, config)?;
    let alpha = Harness::open(temp.path())?;
    alpha.ensure_session(Some("alpha"))?;
    let beta = Harness::open(temp.path())?;
    let beta_session = beta.ensure_session(Some("beta"))?;
    let send = |subject: &str| {
        messaging::send(
            &alpha,
            Recipient::Agent {
                agent: "beta".to_owned(),
            },
            MessageKind::Note,
            subject,
            "body",
            None,
            Vec::new(),
        )
    };
    let mut ids = Vec::new();
    for index in 0..3 {
        ids.push(send(&format!("note {index}"))?);
    }
    // The cap refuses new unacknowledged mail instead of dropping old mail.
    assert!(matches!(
        send("overflow"),
        Err(axvora_harness::HarnessError::Budget(_))
    ));
    let snapshot = alpha.snapshot()?;
    assert!(snapshot.state.collaboration.records.len() <= 3);
    assert_eq!(
        snapshot
            .state
            .collaboration
            .pending_for(&beta_session, "beta")
            .len(),
        3
    );
    // Acknowledging frees capacity; the acknowledged record is pruned.
    messaging::ack_messages(&beta, &ids[..1])?;
    send("after ack")?;
    let snapshot = alpha.snapshot()?;
    assert!(snapshot.state.collaboration.records.len() <= 3);
    assert_eq!(
        snapshot
            .state
            .collaboration
            .pending_for(&beta_session, "beta")
            .len(),
        3
    );
    Ok(())
}
