//! Session-to-session messages stored as mailbox records in the harness state.

use serde::Serialize;

use super::{Identity, id_stamp, identity, require_enabled, retention_cutoff};
use crate::error::{HarnessError, Result};
use crate::learning::sanitize::sanitize_text;
use crate::model::{
    FabricMessage, MailboxRecord, MessageKind, PendingMessage, Recipient, StateFile,
};
use crate::store::{Harness, now_rfc3339};

pub(super) fn clean(value: &str, max: usize, field: &str) -> Result<String> {
    let sanitized = sanitize_text(value, max);
    if sanitized.truncated {
        return Err(HarnessError::Usage(format!(
            "{field} exceeds the {max}-character bound"
        )));
    }
    if sanitized.redactions > 0 {
        return Err(HarnessError::Usage(format!(
            "{field} contains secret or personal data; remove it before sending"
        )));
    }
    Ok(sanitized.text.trim().to_owned())
}

fn validate_recipient(state: &StateFile, recipient: &Recipient, sender: &Identity) -> Result<()> {
    match recipient {
        Recipient::Broadcast => Ok(()),
        Recipient::Agent { agent } => {
            let known = state.sessions.values().any(|info| {
                info.agent.as_deref() == Some(agent.as_str()) && info.id != sender.session
            });
            if known {
                Ok(())
            } else {
                Err(HarnessError::Usage(format!(
                    "unknown or self agent recipient {agent:?}"
                )))
            }
        }
        Recipient::Session { session } => {
            let known = state
                .sessions
                .values()
                .any(|info| &info.id == session && info.id != sender.session);
            if known {
                Ok(())
            } else {
                Err(HarnessError::Usage(format!(
                    "unknown or self session recipient {session:?}"
                )))
            }
        }
    }
}

/// Send one coordination message. Returns its id.
pub fn send(
    h: &Harness,
    to: Recipient,
    kind: MessageKind,
    subject: &str,
    body: &str,
    related_task: Option<String>,
    artifact_ids: Vec<String>,
) -> Result<String> {
    require_enabled(h)?;
    let identity = identity(h)?;
    let config = &h.config_file.collaboration;
    let subject = clean(subject, 200, "subject")?;
    if subject.is_empty() {
        return Err(HarnessError::Usage("subject is empty".to_owned()));
    }
    let body = clean(body, config.max_body_chars, "body")?;
    let related_task = match related_task {
        Some(task) => Some(clean(&task, 100, "task")?),
        None => None,
    };
    if !artifact_ids.is_empty() {
        super::knowledge::validate_shared_artifacts(h, &artifact_ids)?;
    }
    let max_records = config.max_records;
    let cutoff = retention_cutoff(config.retention_days);
    h.mutate_full(|snapshot| {
        validate_recipient(&snapshot.state, &to, &identity)?;
        let now = now_rfc3339();
        let state = &mut snapshot.state.collaboration;
        let id = state.next_id("MSG", &id_stamp());
        state.records.push(MailboxRecord::Message {
            message: Box::new(FabricMessage {
                id: id.clone(),
                from_session: identity.session.clone(),
                from_agent: identity.agent.clone(),
                to,
                kind,
                subject,
                body,
                created_at: now.clone(),
                related_task,
                artifact_ids,
                reply_to: None,
                goal: None,
            }),
        });
        state.prune(max_records, &cutoff);
        if state.records.len() > max_records {
            return Err(HarnessError::Budget(format!(
                "collaboration mailbox is full ({max_records} records) of unacknowledged messages; acknowledge mail before sending more"
            )));
        }
        state.updated_at = now;
        Ok(id)
    })
}

/// Pending messages for this session. With `ack`, every returned message is
/// marked read and acknowledged in the same atomic mutation.
pub fn inbox(h: &Harness, include_read: bool, ack: bool) -> Result<Vec<PendingMessage>> {
    require_enabled(h)?;
    let identity = identity(h)?;
    let snapshot = h.snapshot_full()?;
    let pending: Vec<PendingMessage> = snapshot
        .state
        .collaboration
        .pending_for(&identity.session, &identity.agent)
        .into_iter()
        .filter(|pending| include_read || !pending.read)
        .take(h.config_file.collaboration.inbox_limit)
        .collect();
    if ack && !pending.is_empty() {
        let ids: Vec<String> = pending
            .iter()
            .map(|pending| pending.message.id.clone())
            .collect();
        ack_messages(h, &ids)?;
    }
    Ok(pending)
}

/// Acknowledge messages addressed to this session.
pub fn ack_messages(h: &Harness, ids: &[String]) -> Result<usize> {
    require_enabled(h)?;
    if ids.is_empty() {
        return Ok(0);
    }
    let identity = identity(h)?;
    let max_records = h.config_file.collaboration.max_records;
    let cutoff = retention_cutoff(h.config_file.collaboration.retention_days);
    h.mutate_full(|snapshot| {
        let pending_ids: Vec<String> = snapshot
            .state
            .collaboration
            .pending_for(&identity.session, &identity.agent)
            .into_iter()
            .map(|pending| pending.message.id)
            .collect();
        for id in ids {
            if !pending_ids.contains(id) {
                return Err(HarnessError::Refused(format!(
                    "message {id} is not pending for this session"
                )));
            }
        }
        let now = now_rfc3339();
        let state = &mut snapshot.state.collaboration;
        for id in ids {
            state.records.push(MailboxRecord::Read {
                id: id.clone(),
                by: identity.session.clone(),
            });
            state.records.push(MailboxRecord::Ack {
                id: id.clone(),
                by: identity.session.clone(),
            });
        }
        state.prune(max_records, &cutoff);
        state.updated_at = now;
        Ok(ids.len())
    })
}

/// Mark pending messages read without acknowledging them.
pub fn mark_read(h: &Harness, ids: &[String]) -> Result<usize> {
    require_enabled(h)?;
    let identity = identity(h)?;
    let max_records = h.config_file.collaboration.max_records;
    let cutoff = retention_cutoff(h.config_file.collaboration.retention_days);
    h.mutate_full(|snapshot| {
        let pending_ids: Vec<String> = snapshot
            .state
            .collaboration
            .pending_for(&identity.session, &identity.agent)
            .into_iter()
            .map(|pending| pending.message.id)
            .collect();
        for id in ids {
            if !pending_ids.contains(id) {
                return Err(HarnessError::Refused(format!(
                    "message {id} is not pending for this session"
                )));
            }
        }
        let now = now_rfc3339();
        let state = &mut snapshot.state.collaboration;
        for id in ids {
            state.records.push(MailboxRecord::Read {
                id: id.clone(),
                by: identity.session.clone(),
            });
        }
        state.prune(max_records, &cutoff);
        state.updated_at = now;
        Ok(ids.len())
    })
}

/// Live peer sessions derived from the existing session store.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Peer {
    pub agent: String,
    pub session: String,
    pub last_seen: String,
    pub active_task: Option<String>,
    pub stale: bool,
}

pub fn peers(h: &Harness) -> Result<Vec<Peer>> {
    let snapshot = h.snapshot_full()?;
    let now = now_rfc3339();
    let mut peers: Vec<Peer> = snapshot
        .state
        .sessions
        .values()
        .map(|info| {
            let stale = crate::store::parse_timestamp(&info.last_seen)
                .and_then(|seen| crate::store::parse_timestamp(&now).map(|now| (seen, now)))
                .is_some_and(|(seen, now)| {
                    now.as_second() - seen.as_second()
                        > h.config_file.collaboration.presence_stale_secs as i64
                });
            Peer {
                agent: info.agent.clone().unwrap_or_else(|| "unknown".to_owned()),
                session: info.id.clone(),
                last_seen: info.last_seen.clone(),
                active_task: snapshot.state.active_tasks.get(&info.id).cloned(),
                stale,
            }
        })
        .collect();
    peers.sort_by(|left, right| left.agent.cmp(&right.agent));
    Ok(peers)
}
