//! Curator scheduler state and report types, persisted separately from the
//! curation algorithms.

use serde::{Deserialize, Serialize};

use super::model::LEARNING_SCHEMA;
use super::store::{LearningPaths, read_doc};
use crate::error::Result;
use crate::store::Harness;

/// Persistent curator scheduler and summary.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct CuratorState {
    #[serde(default = "schema")]
    pub schema: u32,
    #[serde(default)]
    pub last_run_at: Option<String>,
    #[serde(default)]
    pub run_count: u64,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub last_summary: Option<String>,
    #[serde(default)]
    pub current_axvora_version: Option<String>,
}

fn schema() -> u32 {
    LEARNING_SCHEMA
}

/// Counters for one curator pass.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct CuratorReport {
    pub dry_run: bool,
    pub checked: u32,
    pub duplicates_merged: u32,
    pub duplicate_conflicts: u32,
    pub contradictions_quarantined: u32,
    pub stale: u32,
    pub ineffective: u32,
    pub unused: u32,
    pub quarantined: u32,
    pub archived: u32,
    pub revalidated: u32,
    pub pruned: u32,
    pub notes: Vec<String>,
}

impl CuratorReport {
    pub fn summary(&self) -> String {
        format!(
            "checked={} merged={} conflicts={} contradictions={} stale={} ineffective={} unused={} quarantined={} archived={} pruned={}",
            self.checked,
            self.duplicates_merged,
            self.duplicate_conflicts,
            self.contradictions_quarantined,
            self.stale,
            self.ineffective,
            self.unused,
            self.quarantined,
            self.archived,
            self.pruned
        )
    }
}

/// Load curator state.
pub fn load_state(h: &Harness) -> Result<CuratorState> {
    read_doc(&LearningPaths::new(h.root()).curator_state())
}
