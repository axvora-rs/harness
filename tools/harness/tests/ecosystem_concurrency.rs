#![allow(clippy::expect_used)]

//! Ecosystem concurrency, bounded growth, notifications, and MCP.

#[path = "support/ecosystem.rs"]
mod support;

use std::collections::HashSet;
use std::fs;
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

use axvora_harness::HarnessError;
use axvora_harness::ecosystem::BoardKind;
use axvora_harness::model::{MessageKind, Recipient};

use support::{Fixture, TestResult, claim, joined};

#[test]
fn concurrent_sessions_keep_every_message() -> TestResult {
    let fixture = Fixture::with_marker(
        &["alpha", "beta", "gamma"],
        "[coordination]
inbox_limit = 100
",
    )?;
    let ecosystem = Arc::new(fixture.ecosystem());
    let collector = fixture.harness("alpha", "collector")?;
    let collector_session = joined(&collector, &ecosystem, "collector", "alpha", false)?;

    // All fallible setup happens before the barrier, so no thread can exit
    // early and strand its peers.
    let mut sessions = Vec::new();
    for (repo, agent) in [
        ("alpha", "worker-1"),
        ("beta", "worker-2"),
        ("gamma", "worker-3"),
    ] {
        let harness = fixture.harness(repo, agent)?;
        sessions.push(joined(&harness, &ecosystem, agent, repo, false)?);
    }

    let barrier = Arc::new(Barrier::new(sessions.len()));
    let mut handles = Vec::new();
    for session in sessions {
        let ecosystem = Arc::clone(&ecosystem);
        let barrier = Arc::clone(&barrier);
        handles.push(std::thread::spawn(move || -> Result<(), String> {
            barrier.wait();
            for index in 0..3 {
                ecosystem
                    .send(
                        &session,
                        Recipient::Broadcast,
                        MessageKind::Note,
                        &format!("{session} message {index}"),
                        "",
                        None,
                        Vec::new(),
                        None,
                    )
                    .map_err(|error| error.to_string())?;
            }
            Ok(())
        }));
    }
    for handle in handles {
        handle.join().map_err(|_| "worker panicked")??;
    }
    let inbox = ecosystem.inbox(&collector_session, false, false)?;
    assert_eq!(inbox.len(), 9);
    let unique: HashSet<&str> = inbox
        .iter()
        .map(|entry| entry.message.id.as_str())
        .collect();
    assert_eq!(unique.len(), 9);
    Ok(())
}

#[test]
fn concurrent_claims_elect_one_owner() -> TestResult {
    let fixture = Fixture::new(&["alpha"])?;
    let ecosystem = Arc::new(fixture.ecosystem());
    let mut sessions = Vec::new();
    for index in 0..3 {
        let harness = fixture.harness("alpha", &format!("racer-{index}"))?;
        sessions.push(joined(
            &harness,
            &ecosystem,
            &format!("racer-{index}"),
            "alpha",
            false,
        )?);
    }
    let barrier = Arc::new(Barrier::new(sessions.len()));
    let handles: Vec<_> = sessions
        .into_iter()
        .map(|session| {
            let ecosystem = Arc::clone(&ecosystem);
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || -> Result<bool, String> {
                barrier.wait();
                match ecosystem.acquire_claim(&claim(&session, Some("alpha"), &["src/shared.rs"])) {
                    Ok(_) => Ok(true),
                    Err(HarnessError::Blocked(_)) => Ok(false),
                    Err(error) => Err(error.to_string()),
                }
            })
        })
        .collect();
    let mut winners = 0;
    for handle in handles {
        if handle.join().map_err(|_| "racer panicked")?? {
            winners += 1;
        }
    }
    assert_eq!(winners, 1);
    Ok(())
}

#[test]
fn metrics_show_bounded_growth_and_context_cost() -> TestResult {
    let fixture = Fixture::with_marker(
        &["alpha", "beta"],
        "[coordination]\nmax_records = 20\ninbox_limit = 100\nmax_board = 5\nmax_claims = 20\n",
    )?;
    let ecosystem = fixture.ecosystem();
    let alpha = fixture.harness("alpha", "agent-a")?;
    let beta = fixture.harness("beta", "agent-b")?;
    let a = joined(&alpha, &ecosystem, "agent-a", "alpha", false)?;
    let b = joined(&beta, &ecosystem, "agent-b", "beta", false)?;

    let started = Instant::now();
    let mut ids = Vec::new();
    for index in 0..20 {
        ids.push(ecosystem.send(
            &a,
            Recipient::Session { session: b.clone() },
            MessageKind::Note,
            &format!("bounded message {index}"),
            "",
            None,
            Vec::new(),
            None,
        )?);
    }
    // A mailbox full of unacknowledged mail applies backpressure instead of
    // silently dropping the oldest message.
    assert!(matches!(
        ecosystem.send(
            &a,
            Recipient::Session { session: b.clone() },
            MessageKind::Note,
            "overflow",
            "",
            None,
            Vec::new(),
            None,
        ),
        Err(HarnessError::Budget(_))
    ));
    // Acknowledging frees capacity and prunes the acknowledged message.
    ecosystem.ack_messages(&b, std::slice::from_ref(&ids[0]))?;
    ecosystem.send(
        &a,
        Recipient::Session { session: b.clone() },
        MessageKind::Note,
        "after ack",
        "",
        None,
        Vec::new(),
        None,
    )?;
    let elapsed = started.elapsed();
    for index in 0..8 {
        ecosystem.board_append(
            BoardKind::Note,
            &a,
            Some("alpha".to_owned()),
            &format!("board note {index}"),
            "",
            Vec::new(),
            None,
        )?;
    }
    let metrics = ecosystem.metrics()?;
    println!(
        "21 durable sends (1 backpressured) in {elapsed:?}; lock retries {}; metrics {metrics:?}",
        axvora_harness::ecosystem::lock_retries()
    );
    assert!(metrics.mailbox_records <= 20);
    assert!(metrics.board_entries <= 5);
    assert!(metrics.state_bytes < 1_000_000);
    assert!(metrics.estimated_context_tokens < 500);
    assert!(elapsed < Duration::from_secs(30));
    Ok(())
}

#[test]
fn contract_notifications_follow_the_dependency_graph() -> TestResult {
    let fixture = Fixture::new(&["runtime", "ai", "axvora", "harness"])?;
    fs::write(
        fixture.root.join("ecosystem.json"),
        r#"{"workspace_edges":[
            {"from_repository":"ai","to_repository":"runtime"},
            {"from_repository":"axvora","to_repository":"runtime"}
        ]}"#,
    )?;
    let ecosystem = fixture.ecosystem();
    let runtime = fixture.harness("runtime", "rt")?;
    let ai = fixture.harness("ai", "ai")?;
    let facade = fixture.harness("axvora", "facade")?;
    let harness = fixture.harness("harness", "h")?;
    let rt = joined(&runtime, &ecosystem, "rt", "runtime", false)?;
    let ai_session = joined(&ai, &ecosystem, "ai", "ai", false)?;
    let facade_session = joined(&facade, &ecosystem, "facade", "axvora", false)?;
    let harness_session = joined(&harness, &ecosystem, "h", "harness", false)?;

    let outcome = ecosystem.notify_contract_change(
        &rt,
        "runtime",
        "axvora-core@0.2",
        "breaking contract change",
        "details",
        false,
    )?;
    assert_eq!(outcome.dependents, vec!["ai", "axvora"]);
    assert!(outcome.delivered.contains(&ai_session));
    assert!(outcome.delivered.contains(&facade_session));
    assert!(!outcome.delivered.contains(&harness_session));
    assert_eq!(ecosystem.inbox(&ai_session, false, false)?.len(), 1);

    // Identical notifications are deduplicated.
    let again = ecosystem.notify_contract_change(
        &rt,
        "runtime",
        "axvora-core@0.2",
        "breaking contract change",
        "details",
        false,
    )?;
    assert!(again.delivered.is_empty());
    assert_eq!(again.skipped.len(), 2);
    Ok(())
}

#[test]
fn ecosystem_mcp_tools_are_scoped_and_registered() -> TestResult {
    let fixture = Fixture::new(&["alpha"])?;
    let root = fixture.root.to_string_lossy().into_owned();
    let tools = axvora_harness::ecosystem::mcp_tools();
    assert!(tools.iter().any(|tool| tool["name"] == "axvora_eco_send"));
    let status = axvora_harness::ecosystem::mcp_call(
        "axvora_eco_status",
        &serde_json::json!({"project_root": root}),
    )
    .expect("known tool")?;
    assert_eq!(status["metrics"]["sessions"], 0);
    let unknown = axvora_harness::ecosystem::mcp_call("axvora_nope", &serde_json::json!({}));
    assert!(unknown.is_none());
    Ok(())
}
