//! Shared ecosystem coordination state.
//!
//! Only coordination data lives here: sessions, claims, cross-repository
//! mailbox records, and board entries. Repository tasks, leases, and evidence
//! stay in each repository's own `.harness`. The mailbox reuses
//! [`CollaborationState`] from the repository-local fabric (Aerial-derived
//! replay, per-session read/ack, bounded pruning).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::model::CollaborationState;

/// Schema of the shared ecosystem coordination document.
pub const ECO_SCHEMA: u32 = 1;

fn default_schema() -> u32 {
    ECO_SCHEMA
}

/// Explicit session status; liveness is always derived from `last_seen`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionStatus {
    /// Working or connected.
    #[default]
    Active,
    /// Connected but not working.
    Idle,
    /// Cleanly left; its claims are released.
    Left,
}

/// One session participating from a repository.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct EcoSession {
    pub session: String,
    pub agent: String,
    pub repo: String,
    #[serde(default)]
    pub status: SessionStatus,
    /// Whether this session may take ecosystem-wide claims.
    #[serde(default)]
    pub ecosystem_scope: bool,
    pub started_at: String,
    pub last_seen: String,
    #[serde(default)]
    pub heartbeat_seq: u64,
}

/// Derived liveness; never trusted from stored status.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Liveness {
    /// Seen within the configured stale window.
    Live,
    /// Between the stale and offline windows.
    Stale,
    /// Beyond the offline window.
    Offline,
    /// Explicitly left.
    Gone,
}

impl Liveness {
    /// Whether the owner may still be working.
    pub fn blocks_reclaim(self) -> bool {
        matches!(self, Self::Live | Self::Stale)
    }
}

/// What a claim protects.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimKind {
    /// Files or directories described by glob patterns.
    File,
    /// A task id.
    Task,
    /// A contract name or version.
    Contract,
    /// Any other named resource.
    Resource,
}

impl ClaimKind {
    /// Parse the CLI spelling.
    pub fn parse(value: &str) -> Option<Self> {
        match value.replace('_', "-").as_str() {
            "file" => Some(Self::File),
            "task" => Some(Self::Task),
            "contract" => Some(Self::Contract),
            "resource" => Some(Self::Resource),
            _ => None,
        }
    }

    /// Stable spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Task => "task",
            Self::Contract => "contract",
            Self::Resource => "resource",
        }
    }
}

/// One repository-scoped or ecosystem-scoped claim.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct EcoClaim {
    pub id: String,
    pub session: String,
    pub agent: String,
    /// `None` means ecosystem-wide.
    #[serde(default)]
    pub repo: Option<String>,
    pub kind: ClaimKind,
    pub scope: Vec<String>,
    #[serde(default)]
    pub reason: String,
    pub created_at: String,
    pub heartbeat_at: String,
    pub expires_at: String,
    #[serde(default)]
    pub released_at: Option<String>,
    #[serde(default)]
    pub recovered_from: Option<String>,
}

impl EcoClaim {
    /// Active means unreleased and unexpired at `now` (RFC 3339, UTC).
    pub fn is_active(&self, now: &str) -> bool {
        self.released_at.is_none() && self.expires_at.as_str() > now
    }
}

/// Kind of shared board entry.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoardKind {
    /// Free-form observation.
    Note,
    /// Architecture or process decision.
    Decision,
    /// Contract change that dependent repositories must know about.
    Contract,
}

impl BoardKind {
    /// Parse the CLI spelling.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "note" => Some(Self::Note),
            "decision" => Some(Self::Decision),
            "contract" => Some(Self::Contract),
            _ => None,
        }
    }

    /// Stable spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Note => "note",
            Self::Decision => "decision",
            Self::Contract => "contract",
        }
    }
}

/// Immutable shared board entry; corrections supersede instead of editing.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct EcoBoardEntry {
    pub seq: u64,
    pub id: String,
    pub kind: BoardKind,
    pub session: String,
    pub agent: String,
    #[serde(default)]
    pub repo: Option<String>,
    pub summary: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub refs: Vec<String>,
    #[serde(default)]
    pub supersedes: Option<String>,
    pub created_at: String,
}

/// The whole shared coordination document, written atomically.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EcosystemState {
    #[serde(default = "default_schema")]
    pub schema: u32,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub updated_at: String,
    /// Cross-repository mailbox and intent records (reused wholesale).
    #[serde(default)]
    pub coordination: CollaborationState,
    #[serde(default)]
    pub sessions: BTreeMap<String, EcoSession>,
    #[serde(default)]
    pub claims: Vec<EcoClaim>,
    #[serde(default)]
    pub board: Vec<EcoBoardEntry>,
}

impl Default for EcosystemState {
    fn default() -> Self {
        Self {
            schema: ECO_SCHEMA,
            revision: 0,
            updated_at: String::new(),
            coordination: CollaborationState::default(),
            sessions: BTreeMap::new(),
            claims: Vec::new(),
            board: Vec::new(),
        }
    }
}
