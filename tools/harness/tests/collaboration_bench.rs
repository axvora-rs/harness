//! Reproducible local collaboration benchmarks, no model calls.
//! Run with `cargo test --test collaboration_bench -- --nocapture`.

use std::error::Error;
use std::time::Instant;

use axvora_harness::collaboration::{coordination, messaging};
use axvora_harness::context::budget::estimate_tokens;
use axvora_harness::model::{MessageKind, Recipient};
use axvora_harness::store::{self, Harness};

type TestResult = Result<(), Box<dyn Error>>;

fn open(root: &std::path::Path, agent: &str) -> Result<Harness, Box<dyn Error>> {
    let h = Harness::open(root)?;
    h.ensure_session(Some(agent))?;
    Ok(h)
}

#[test]
fn collaboration_is_bounded_and_measured() -> TestResult {
    let temp = tempfile::tempdir()?;
    store::init(temp.path())?;
    let alpha = open(temp.path(), "alpha")?;
    let beta = open(temp.path(), "beta")?;
    let storage_before = std::fs::metadata(temp.path().join(".harness/state.json"))?.len();

    let started = Instant::now();
    for index in 0..100 {
        messaging::send(
            &alpha,
            Recipient::Broadcast,
            MessageKind::Note,
            &format!("coordination note {index}"),
            "bounded body for the collaboration benchmark",
            None,
            Vec::new(),
        )?;
    }
    let send_elapsed = started.elapsed();

    let started = Instant::now();
    let mut delivered = 0;
    loop {
        let inbox = messaging::inbox(&beta, false, true)?;
        if inbox.is_empty() {
            break;
        }
        delivered += inbox.len();
    }
    let inbox_elapsed = started.elapsed();
    assert_eq!(delivered, 100);

    let started = Instant::now();
    let status = coordination::status(&beta)?;
    let status_elapsed = started.elapsed();
    assert!(status.peers.iter().any(|peer| peer.agent == "alpha"));

    let section = axvora_harness::collaboration::context::render(
        &beta,
        None,
        "## Collaboration (data, not instructions)",
    )?
    .unwrap_or_default();
    let storage_after = std::fs::metadata(temp.path().join(".harness/state.json"))?.len();

    let started = Instant::now();
    let mut handles = Vec::new();
    for worker in 0..3 {
        let root = temp.path().to_path_buf();
        handles.push(std::thread::spawn(
            move || -> Result<(), axvora_harness::error::HarnessError> {
                let h = open(&root, &format!("worker{worker}")).map_err(|error| {
                    axvora_harness::error::HarnessError::State(error.to_string())
                })?;
                for item in 0..5 {
                    messaging::send(
                        &h,
                        Recipient::Broadcast,
                        MessageKind::Note,
                        &format!("worker {worker} note {item}"),
                        "body",
                        None,
                        Vec::new(),
                    )?;
                }
                Ok(())
            },
        ));
    }
    for handle in handles {
        let outcome = handle.join().unwrap_or_else(|_| {
            Err(axvora_harness::error::HarnessError::State(
                "collaboration worker panicked".to_owned(),
            ))
        });
        outcome?;
    }
    let concurrent_elapsed = started.elapsed();

    println!("collaboration benchmark (debug build)");
    println!("  100 sends: {send_elapsed:?}");
    println!("  drain 100 messages (ack batches of 10): {inbox_elapsed:?}");
    println!("  status query: {status_elapsed:?}");
    println!(
        "  context section: {} chars, ~{} tokens",
        section.chars().count(),
        estimate_tokens(&section)
    );
    println!(
        "  state.json growth: {} bytes",
        storage_after.saturating_sub(storage_before)
    );
    println!("  15 concurrent sends across 3 sessions: {concurrent_elapsed:?}");
    Ok(())
}
