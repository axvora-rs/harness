//! Serializable collaboration state committed with the harness snapshot.
//!
//! The mailbox record/replay shape is adapted from Aerial's MIT-licensed
//! `src/mailbox.rs` (envelope + ack records, pending replay). AXVORA layers
//! per-session read/ack tracking and task/requirement intents on top.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::schema_default;
use crate::error::{HarnessError, Result};

fn default_true() -> bool {
    true
}
fn default_max_records() -> usize {
    500
}
fn default_max_intents() -> usize {
    100
}
fn default_retention_days() -> u64 {
    14
}
fn default_intent_ttl_secs() -> u64 {
    1800
}
fn default_similarity_percent() -> u8 {
    60
}
fn default_inbox_limit() -> usize {
    10
}
fn default_max_body_chars() -> usize {
    4000
}
fn default_presence_stale_secs() -> u64 {
    3600
}

/// Collaboration limits and policy.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct CollaborationConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_max_records")]
    pub max_records: usize,
    #[serde(default = "default_max_intents")]
    pub max_intents: usize,
    #[serde(default = "default_retention_days")]
    pub retention_days: u64,
    #[serde(default = "default_intent_ttl_secs")]
    pub intent_ttl_secs: u64,
    /// Token-set similarity at which two intents are considered duplicates.
    #[serde(default = "default_similarity_percent")]
    pub similarity_threshold_percent: u8,
    #[serde(default = "default_inbox_limit")]
    pub inbox_limit: usize,
    #[serde(default = "default_max_body_chars")]
    pub max_body_chars: usize,
    /// A session older than this is shown as stale presence.
    #[serde(default = "default_presence_stale_secs")]
    pub presence_stale_secs: u64,
}

impl Default for CollaborationConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_records: default_max_records(),
            max_intents: default_max_intents(),
            retention_days: default_retention_days(),
            intent_ttl_secs: default_intent_ttl_secs(),
            similarity_threshold_percent: default_similarity_percent(),
            inbox_limit: default_inbox_limit(),
            max_body_chars: default_max_body_chars(),
            presence_stale_secs: default_presence_stale_secs(),
        }
    }
}

impl CollaborationConfig {
    pub fn validate(&self) -> Result<()> {
        if self.max_records == 0
            || self.max_intents == 0
            || self.inbox_limit == 0
            || self.max_body_chars == 0
            || self.presence_stale_secs == 0
        {
            return Err(HarnessError::Config(
                "collaboration limits must be greater than zero".to_owned(),
            ));
        }
        if self.similarity_threshold_percent == 0 || self.similarity_threshold_percent > 100 {
            return Err(HarnessError::Config(
                "collaboration similarity threshold must be within 1..=100".to_owned(),
            ));
        }
        Ok(())
    }

    pub fn similarity_threshold(&self) -> f32 {
        f32::from(self.similarity_threshold_percent) / 100.0
    }
}

/// Address of one coordination message.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Recipient {
    Broadcast,
    Agent { agent: String },
    Session { session: String },
}

impl Recipient {
    pub fn label(&self) -> String {
        match self {
            Self::Broadcast => "broadcast".to_owned(),
            Self::Agent { agent } => format!("agent:{agent}"),
            Self::Session { session } => format!("session:{session}"),
        }
    }
}

/// Purpose of a coordination message.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MessageKind {
    #[default]
    Note,
    Request,
    Decision,
    KnowledgeShare,
    Handoff,
}

impl MessageKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Note => "note",
            Self::Request => "request",
            Self::Decision => "decision",
            Self::KnowledgeShare => "knowledge_share",
            Self::Handoff => "handoff",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "note" => Self::Note,
            "request" => Self::Request,
            "decision" => Self::Decision,
            "knowledge_share" | "share" => Self::KnowledgeShare,
            "handoff" => Self::Handoff,
            _ => return None,
        })
    }
}

/// One bounded coordination message. Body text is untrusted data.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct FabricMessage {
    pub id: String,
    pub from_session: String,
    pub from_agent: String,
    pub to: Recipient,
    #[serde(default)]
    pub kind: MessageKind,
    pub subject: String,
    pub body: String,
    pub created_at: String,
    #[serde(default)]
    pub related_task: Option<String>,
    #[serde(default)]
    pub artifact_ids: Vec<String>,
    #[serde(default)]
    pub reply_to: Option<String>,
    /// Persistent Goal Engine reference, when a goal engine is present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<String>,
}

impl FabricMessage {
    pub fn is_for(&self, session: &str, agent: &str) -> bool {
        if self.from_session == session {
            return false;
        }
        match &self.to {
            Recipient::Broadcast => true,
            Recipient::Agent { agent: target } => target == agent,
            Recipient::Session { session: target } => target == session,
        }
    }
}

/// Append-only mailbox record. Adapted from Aerial's `MailboxRecord`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MailboxRecord {
    Message { message: Box<FabricMessage> },
    Read { id: String, by: String },
    Ack { id: String, by: String },
}

/// A pending message plus this session's read state.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PendingMessage {
    pub message: FabricMessage,
    pub read: bool,
}

/// Announced work, used to de-conflict parallel sessions.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct WorkIntent {
    pub id: String,
    pub session: String,
    pub agent: String,
    pub summary: String,
    #[serde(default)]
    pub task: Option<String>,
    #[serde(default)]
    pub requirement: Option<String>,
    pub created_at: String,
    pub expires_at: String,
    #[serde(default)]
    pub released_at: Option<String>,
}

impl WorkIntent {
    pub fn is_active(&self, now: &str) -> bool {
        self.released_at.is_none() && self.expires_at.as_str() > now
    }
}

/// Collaboration state persisted inside `state.json` and committed through
/// the existing snapshot journal.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct CollaborationState {
    #[serde(default = "schema_default")]
    pub schema: u32,
    #[serde(default)]
    pub next_sequence: u64,
    #[serde(default)]
    pub records: Vec<MailboxRecord>,
    #[serde(default)]
    pub intents: Vec<WorkIntent>,
    #[serde(default)]
    pub updated_at: String,
}

impl Default for CollaborationState {
    fn default() -> Self {
        Self {
            schema: super::SCHEMA,
            next_sequence: 0,
            records: Vec::new(),
            intents: Vec::new(),
            updated_at: String::new(),
        }
    }
}

impl CollaborationState {
    pub fn next_id(&mut self, prefix: &str, stamp: &str) -> String {
        self.next_sequence = self.next_sequence.saturating_add(1);
        format!("{prefix}-{stamp}-{}", self.next_sequence)
    }

    /// Replay records into this session's pending mailbox. Read and ack
    /// markers are per session; the replay shape follows Aerial's
    /// `Mailbox::pending` (MIT).
    pub fn pending_for(&self, session: &str, agent: &str) -> Vec<PendingMessage> {
        let mut order = Vec::new();
        let mut messages: BTreeMap<String, FabricMessage> = BTreeMap::new();
        let mut read = BTreeSet::new();
        let mut acked = BTreeSet::new();
        for record in &self.records {
            match record {
                MailboxRecord::Message { message } => {
                    if message.is_for(session, agent)
                        && !acked.contains(&message.id)
                        && !messages.contains_key(&message.id)
                    {
                        order.push(message.id.clone());
                        messages.insert(message.id.clone(), message.as_ref().clone());
                    }
                }
                MailboxRecord::Read { id, by } if by == session => {
                    read.insert(id.clone());
                }
                MailboxRecord::Ack { id, by } if by == session => {
                    acked.insert(id.clone());
                    messages.remove(id);
                }
                MailboxRecord::Read { .. } | MailboxRecord::Ack { .. } => {}
            }
        }
        order
            .into_iter()
            .filter_map(|id| {
                messages.remove(&id).map(|message| PendingMessage {
                    read: read.contains(&id),
                    message,
                })
            })
            .collect()
    }

    /// Drop expired records and then the oldest messages until bounded.
    pub fn prune(&mut self, max_records: usize, cutoff: &str) -> u32 {
        // Only acknowledged messages may ever be dropped. Unacknowledged mail
        // is durable: callers apply backpressure instead of losing it.
        let acked: BTreeSet<String> = self
            .records
            .iter()
            .filter_map(|record| match record {
                MailboxRecord::Ack { id, .. } => Some(id.clone()),
                _ => None,
            })
            .collect();
        let expired: BTreeSet<String> = self
            .records
            .iter()
            .filter_map(|record| match record {
                MailboxRecord::Message { message }
                    if message.created_at.as_str() < cutoff && acked.contains(&message.id) =>
                {
                    Some(message.id.clone())
                }
                _ => None,
            })
            .collect();
        let mut dropped = expired.len() as u32;
        self.records.retain(|record| match record {
            MailboxRecord::Message { message } => !expired.contains(&message.id),
            MailboxRecord::Read { id, .. } | MailboxRecord::Ack { id, .. } => !expired.contains(id),
        });
        while self.records.len() > max_records {
            let Some(oldest) = self.records.iter().find_map(|record| match record {
                MailboxRecord::Message { message } if acked.contains(&message.id) => {
                    Some(message.id.clone())
                }
                _ => None,
            }) else {
                break;
            };
            self.records.retain(|record| match record {
                MailboxRecord::Message { message } => message.id != oldest,
                MailboxRecord::Read { id, .. } | MailboxRecord::Ack { id, .. } => id != &oldest,
            });
            dropped = dropped.saturating_add(1);
        }
        dropped
    }

    /// Release every intent held by a session (handoff).
    pub fn release_session(&mut self, session: &str, at: &str) {
        for intent in &mut self.intents {
            if intent.session == session && intent.released_at.is_none() {
                intent.released_at = Some(at.to_owned());
            }
        }
    }
}
