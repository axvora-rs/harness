//! Mailbox pruning contract: unacknowledged mail is never dropped.

use axvora_harness::model::{
    CollaborationState, FabricMessage, MailboxRecord, MessageKind, Recipient,
};

fn message(id: &str, created_at: &str) -> MailboxRecord {
    MailboxRecord::Message {
        message: Box::new(FabricMessage {
            id: id.to_owned(),
            from_session: "S-sender".to_owned(),
            from_agent: "sender".to_owned(),
            to: Recipient::Broadcast,
            kind: MessageKind::Note,
            subject: format!("subject {id}"),
            body: String::new(),
            created_at: created_at.to_owned(),
            related_task: None,
            artifact_ids: Vec::new(),
            reply_to: None,
            goal: None,
        }),
    }
}

fn ack(id: &str) -> MailboxRecord {
    MailboxRecord::Ack {
        id: id.to_owned(),
        by: "S-receiver".to_owned(),
    }
}

#[test]
fn unacknowledged_messages_survive_retention_and_cap() {
    let mut state = CollaborationState {
        records: vec![
            message("M-1", "2020-01-01T00:00:00Z"),
            message("M-2", "2020-01-01T00:00:01Z"),
            message("M-3", "2020-01-01T00:00:02Z"),
        ],
        ..CollaborationState::default()
    };

    // A cutoff in the future and a cap of one cannot remove unacked mail.
    let dropped = state.prune(1, "2999-01-01T00:00:00Z");
    assert_eq!(dropped, 0);
    assert_eq!(state.records.len(), 3);

    // Once acknowledged, the message and its markers are prunable.
    state.records.push(ack("M-1"));
    let dropped = state.prune(1, "2999-01-01T00:00:00Z");
    assert!(dropped >= 1);
    assert!(!state.records.iter().any(|record| match record {
        MailboxRecord::Message { message } => message.id == "M-1",
        MailboxRecord::Read { id, .. } | MailboxRecord::Ack { id, .. } => id == "M-1",
    }));
    // The other two remain: still unacknowledged, still over the cap.
    assert_eq!(
        state
            .records
            .iter()
            .filter(|record| matches!(record, MailboxRecord::Message { .. }))
            .count(),
        2
    );
}

#[test]
fn acked_messages_are_pruned_by_cap() {
    let mut state = CollaborationState {
        records: vec![
            message("M-1", "2026-01-01T00:00:00Z"),
            ack("M-1"),
            message("M-2", "2026-01-01T00:00:01Z"),
        ],
        ..CollaborationState::default()
    };

    let dropped = state.prune(1, "2026-01-01T00:00:00Z");
    assert_eq!(dropped, 1);
    assert_eq!(state.records.len(), 1);
}
