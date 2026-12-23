//! Cross-session collaboration fabric: black-box contracts.
//!
//! These exercise the public API through real `Harness` instances sharing one
//! project root, including concurrent sessions in separate threads.

use std::collections::HashSet;
use std::path::Path;

use axvora_harness::Harness;
use axvora_harness::collaboration::{coordination, messaging};
use axvora_harness::model::{MessageKind, Recipient};
use axvora_harness::store;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn open(root: &Path, agent: &str) -> Result<Harness, Box<dyn std::error::Error>> {
    let harness = Harness::open(root)?;
    harness.ensure_session(Some(agent))?;
    Ok(harness)
}

#[test]
fn directed_mail_is_private_and_ack_is_idempotent() -> TestResult {
    let temp = tempfile::tempdir()?;
    store::init(temp.path())?;
    let alice = open(temp.path(), "alice")?;
    let bob = open(temp.path(), "bob")?;

    let id = messaging::send(
        &alice,
        Recipient::Agent {
            agent: "bob".to_owned(),
        },
        MessageKind::Note,
        "hello bob",
        "one durable message",
        None,
        Vec::new(),
    )?;

    let inbox = messaging::inbox(&bob, false, false)?;
    assert_eq!(inbox.len(), 1);
    assert_eq!(inbox[0].message.id, id);
    assert!(!inbox[0].read);
    // The sender never sees its own mail.
    assert!(messaging::inbox(&alice, false, false)?.is_empty());

    // Read without ack keeps it pending but marks it read.
    assert_eq!(messaging::mark_read(&bob, std::slice::from_ref(&id))?, 1);
    let inbox = messaging::inbox(&bob, true, false)?;
    assert!(inbox[0].read);
    // The read flag hides it from the default (unread) view, but it is still
    // unacknowledged and therefore still pending for ack purposes.
    assert!(messaging::inbox(&bob, false, false)?.is_empty());
    assert_eq!(messaging::inbox(&bob, true, false)?.len(), 1);

    // Ack retires it; a second ack is refused because it is no longer pending.
    assert_eq!(messaging::ack_messages(&bob, std::slice::from_ref(&id))?, 1);
    assert!(messaging::inbox(&bob, true, false)?.is_empty());
    assert!(messaging::ack_messages(&bob, &[id]).is_err());
    Ok(())
}

#[test]
fn broadcast_reaches_peers_but_not_the_sender() -> TestResult {
    let temp = tempfile::tempdir()?;
    store::init(temp.path())?;
    let alice = open(temp.path(), "alice")?;
    let bob = open(temp.path(), "bob")?;
    let carol = open(temp.path(), "carol")?;

    messaging::send(
        &alice,
        Recipient::Broadcast,
        MessageKind::Decision,
        "fabric decision",
        "use the snapshot journal",
        None,
        Vec::new(),
    )?;

    for peer in [&bob, &carol] {
        let inbox = messaging::inbox(peer, false, false)?;
        assert_eq!(inbox.len(), 1);
        assert_eq!(inbox[0].message.kind, MessageKind::Decision);
    }
    assert!(messaging::inbox(&alice, false, false)?.is_empty());
    Ok(())
}

#[test]
fn overlapping_work_is_blocked_unless_forced() -> TestResult {
    let temp = tempfile::tempdir()?;
    store::init(temp.path())?;
    let alice = open(temp.path(), "alice")?;
    let bob = open(temp.path(), "bob")?;

    let first = coordination::announce(
        &alice,
        "implement collaboration fabric reservations",
        None,
        None,
        false,
    )?;
    assert!(first.overlaps.is_empty());

    let blocked = coordination::announce(
        &bob,
        "implement collaboration fabric reservations",
        None,
        None,
        false,
    );
    assert!(matches!(
        blocked,
        Err(axvora_harness::HarnessError::Blocked(_))
    ));

    let forced = coordination::announce(
        &bob,
        "implement collaboration fabric reservations",
        None,
        None,
        true,
    )?;
    assert_eq!(forced.overlaps, vec![first.intent_id.clone()]);

    assert_eq!(coordination::release_intent(&bob, None)?, 1);
    // Alice's intent is still active until she releases it.
    assert_eq!(coordination::release_intent(&alice, None)?, 1);
    Ok(())
}

#[test]
fn concurrent_sessions_do_not_lose_broadcast_messages() -> TestResult {
    let temp = tempfile::tempdir()?;
    store::init(temp.path())?;
    let root = temp.path().to_path_buf();
    let receiver = open(&root, "receiver")?;

    let workers = 3;
    let per_worker = 3;
    let mut handles = Vec::new();
    for worker in 0..workers {
        let root = root.clone();
        handles.push(std::thread::spawn(move || -> Result<(), String> {
            let harness = Harness::open(&root).map_err(|error| error.to_string())?;
            harness
                .ensure_session(Some(&format!("worker-{worker}")))
                .map_err(|error| error.to_string())?;
            for index in 0..per_worker {
                messaging::send(
                    &harness,
                    Recipient::Broadcast,
                    MessageKind::Note,
                    &format!("worker {worker} message {index}"),
                    "",
                    None,
                    Vec::new(),
                )
                .map_err(|error| error.to_string())?;
            }
            Ok(())
        }));
    }
    for handle in handles {
        handle.join().map_err(|_| "worker panicked")??;
    }

    let inbox = messaging::inbox(&receiver, false, false)?;
    assert_eq!(inbox.len(), workers * per_worker);
    let unique: HashSet<&str> = inbox
        .iter()
        .map(|pending| pending.message.id.as_str())
        .collect();
    assert_eq!(unique.len(), workers * per_worker);
    Ok(())
}
