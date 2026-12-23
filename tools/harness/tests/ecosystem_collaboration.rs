#![allow(clippy::expect_used)]

//! Ecosystem mail, claims, recovery, and authorization.

#[path = "support/ecosystem.rs"]
mod support;

use std::fs;
use std::time::Duration;

use axvora_harness::Harness;
use axvora_harness::HarnessError;
use axvora_harness::ecosystem::BoardKind;
use axvora_harness::goal::{self, AcceptanceSpec, CreateRequest};
use axvora_harness::model::{MessageKind, Recipient};

use support::{Fixture, TestResult, claim, joined};

#[test]
fn cross_repository_mail_is_durable_private_and_goal_linked() -> TestResult {
    let fixture = Fixture::new(&["alpha", "beta", "gamma"])?;
    let ecosystem = fixture.ecosystem();
    let alpha = fixture.harness("alpha", "agent-a")?;
    let beta = fixture.harness("beta", "agent-b")?;
    let gamma = fixture.harness("gamma", "agent-c")?;
    let a = joined(&alpha, &ecosystem, "agent-a", "alpha", false)?;
    let b = joined(&beta, &ecosystem, "agent-b", "beta", false)?;
    let c = joined(&gamma, &ecosystem, "agent-c", "gamma", false)?;

    let goal = goal::create(
        &alpha,
        CreateRequest {
            title: "ship the fabric".to_owned(),
            objective: "make cross-repository collaboration real".to_owned(),
            requirements: Vec::new(),
            acceptance: vec![AcceptanceSpec {
                statement: "cross-repository messages are durable".to_owned(),
                requirement: None,
                gate: None,
            }],
            repositories: vec!["alpha".to_owned()],
            paths: Vec::new(),
            token_limit: None,
            model_call_limit: None,
            attempt_limit: None,
            duration_limit_secs: None,
        },
    )?;

    let id = ecosystem.send(
        &a,
        Recipient::Session { session: b.clone() },
        MessageKind::Request,
        "review contract",
        "please review the shared contract",
        Some("T-1".to_owned()),
        Vec::new(),
        Some(goal.id.clone()),
    )?;
    let inbox = ecosystem.inbox(&b, false, false)?;
    assert_eq!(inbox.len(), 1);
    assert_eq!(inbox[0].message.id, id);
    assert_eq!(inbox[0].message.goal.as_deref(), Some(goal.id.as_str()));
    // Other repositories and the sender never see it.
    assert!(ecosystem.inbox(&c, false, false)?.is_empty());
    assert!(ecosystem.inbox(&a, false, false)?.is_empty());

    // Agent addressing works when the name is unique.
    let second = ecosystem.send(
        &a,
        Recipient::Agent {
            agent: "agent-b".to_owned(),
        },
        MessageKind::Note,
        "agent route",
        "",
        None,
        Vec::new(),
        None,
    )?;
    assert_eq!(ecosystem.inbox(&b, false, false)?.len(), 2);

    // Ack is per session and idempotent.
    ecosystem.ack_messages(&b, std::slice::from_ref(&id))?;
    assert!(
        ecosystem
            .ack_messages(&b, std::slice::from_ref(&id))
            .is_err()
    );
    assert_eq!(ecosystem.inbox(&b, true, false)?.len(), 1);

    // Reopening the repository does not lose the shared mailbox.
    let reopened = Harness::open(&fixture.root.join("beta"))?;
    assert_eq!(reopened.ensure_session(Some("agent-b"))?, b);
    assert_eq!(ecosystem.inbox(&b, false, false)?.len(), 1);
    assert_eq!(ecosystem.inbox(&b, false, false)?[0].message.id, second);

    // A goal reference must exist in the sender's own repository.
    assert!(
        ecosystem
            .send(
                &a,
                Recipient::Session { session: b.clone() },
                MessageKind::Note,
                "dangling goal",
                "",
                None,
                Vec::new(),
                Some("GOAL-does-not-exist".to_owned()),
            )
            .is_err()
    );
    Ok(())
}

#[test]
fn claims_conflict_dedup_and_stay_authorized() -> TestResult {
    let fixture = Fixture::new(&["alpha", "beta"])?;
    let ecosystem = fixture.ecosystem();
    let one = fixture.harness("alpha", "agent-1")?;
    let two = fixture.harness("alpha", "agent-2")?;
    let three = fixture.harness("beta", "agent-3")?;
    let s1 = joined(&one, &ecosystem, "agent-1", "alpha", false)?;
    let s2 = joined(&two, &ecosystem, "agent-2", "alpha", false)?;
    let s3 = joined(&three, &ecosystem, "agent-3", "beta", false)?;

    let held = ecosystem.acquire_claim(&claim(&s1, Some("alpha"), &["src/**"]))?;
    // Duplicate execution by the same owner extends one claim, not two.
    let again = ecosystem.acquire_claim(&claim(&s1, Some("alpha"), &["src/**"]))?;
    assert_eq!(again.id, held.id);
    assert_eq!(ecosystem.claims(false)?.len(), 1);

    // Overlapping work in the same repository is blocked.
    assert!(matches!(
        ecosystem.acquire_claim(&claim(&s2, Some("alpha"), &["src/lib.rs"])),
        Err(HarnessError::Blocked(_))
    ));
    // A session registered to beta cannot claim alpha.
    assert!(matches!(
        ecosystem.acquire_claim(&claim(&s3, Some("alpha"), &["src/lib.rs"])),
        Err(HarnessError::Refused(_))
    ));
    // Disjoint repository scope is free.
    let beta_claim = ecosystem.acquire_claim(&claim(&s3, Some("beta"), &["src/lib.rs"]))?;

    // Ecosystem scope needs explicit registration.
    assert!(matches!(
        ecosystem.acquire_claim(&claim(&s3, None, &["alpha/src/lib.rs"])),
        Err(HarnessError::Refused(_))
    ));

    // Releasing the alpha claim lets the other alpha session take it.
    ecosystem.release_claim(&held.id, &s1)?;
    let taken = ecosystem.acquire_claim(&claim(&s2, Some("alpha"), &["src/lib.rs"]))?;
    assert_eq!(taken.repo.as_deref(), Some("alpha"));
    ecosystem.release_claim(&beta_claim.id, &s3)?;
    Ok(())
}

#[test]
fn stale_sessions_are_reported_and_dead_claims_recovered() -> TestResult {
    let fixture = Fixture::with_marker(
        &["alpha", "beta"],
        "[coordination]\nstale_after_secs = 0\noffline_after_secs = 3600\n",
    )?;
    let ecosystem = fixture.ecosystem();
    let alpha = fixture.harness("alpha", "agent-a")?;
    let beta = fixture.harness("beta", "agent-b")?;
    let a = joined(&alpha, &ecosystem, "agent-a", "alpha", false)?;
    let _b = joined(&beta, &ecosystem, "agent-b", "beta", false)?;
    let held = ecosystem.acquire_claim(&claim(&a, Some("alpha"), &["src/**"]))?;

    std::thread::sleep(Duration::from_millis(2_100));
    // Stale is reported but never reclaimed: slow is not dead.
    let report = ecosystem.recover(false)?;
    assert!(report.stale_sessions.contains(&a));
    assert!(report.released_claims.is_empty());
    assert!(
        ecosystem
            .claims(false)?
            .iter()
            .any(|entry| entry.id == held.id)
    );

    // Once the owner is offline, an explicit takeover succeeds and the old
    // claim records where it came from.
    fs::write(
        fixture.root.join("axvora-ecosystem.toml"),
        "schema = 1\nid = \"test-eco\"\n[coordination]\nstale_after_secs = 0\noffline_after_secs = 0\n",
    )?;
    let ecosystem = fixture.ecosystem();
    // b is registered to beta, so give alpha a second session for the claim.
    let alpha_two = fixture.harness("alpha", "agent-a2")?;
    let a2 = joined(&alpha_two, &ecosystem, "agent-a2", "alpha", false)?;
    let mut request = claim(&a2, Some("alpha"), &["src/lib.rs"]);
    request.takeover = true;
    let recovered = ecosystem.acquire_claim(&request)?;
    assert_eq!(recovered.repo.as_deref(), Some("alpha"));
    assert!(ecosystem.claims(true)?.iter().any(|entry| {
        entry.id == held.id && entry.recovered_from.as_deref() == Some(a.as_str())
    }));

    // Real recovery marks the dead session left.
    let report = ecosystem.recover(false)?;
    assert!(report.recovered_sessions.contains(&a));
    let session = ecosystem
        .sessions()?
        .into_iter()
        .find(|session| session.session == a)
        .expect("session still recorded");
    assert_eq!(
        session.status,
        axvora_harness::ecosystem::SessionStatus::Left
    );
    Ok(())
}

#[test]
fn unauthorized_identity_scope_and_targets_are_refused() -> TestResult {
    let fixture = Fixture::new(&["alpha", "beta"])?;
    let ecosystem = fixture.ecosystem();
    let alpha = fixture.harness("alpha", "agent-a")?;
    let beta = fixture.harness("beta", "agent-b")?;
    let a = joined(&alpha, &ecosystem, "agent-a", "alpha", false)?;
    let _b = joined(&beta, &ecosystem, "agent-b", "beta", false)?;

    assert!(matches!(
        ecosystem.acquire_claim(&claim(&a, Some("beta"), &["src/**"])),
        Err(HarnessError::Refused(_))
    ));
    assert!(matches!(
        ecosystem.acquire_claim(&claim(&a, None, &["README.md"])),
        Err(HarnessError::Refused(_))
    ));
    assert!(
        ecosystem
            .acquire_claim(&claim(&a, Some("../escape"), &["x"]))
            .is_err()
    );
    assert!(ecosystem.inbox("S-unknown", false, false).is_err());
    assert!(
        ecosystem
            .send(
                &a,
                Recipient::Session {
                    session: "S-unknown".to_owned()
                },
                MessageKind::Note,
                "target",
                "",
                None,
                Vec::new(),
                None,
            )
            .is_err()
    );
    assert!(
        ecosystem
            .send(
                &a,
                Recipient::Session { session: a.clone() },
                MessageKind::Note,
                "self",
                "",
                None,
                Vec::new(),
                None,
            )
            .is_err()
    );
    assert!(
        ecosystem
            .board_append(
                BoardKind::Note,
                &a,
                Some("beta".to_owned()),
                "wrong repo",
                "",
                Vec::new(),
                None,
            )
            .is_err()
    );
    Ok(())
}
