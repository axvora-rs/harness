//! Pack import ledger and auditable rollback.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::model::{LEARNING_SCHEMA, LifecycleState};
use super::store::{
    LearningPaths, read_artifacts, read_doc, write_artifacts, write_doc, write_history,
};
use crate::error::{HarnessError, Result};
use crate::store::{Harness, now_rfc3339};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PackLedger {
    #[serde(default = "schema")]
    pub schema: u32,
    #[serde(default)]
    pub packs: Vec<PackRecord>,
}

impl Default for PackLedger {
    fn default() -> Self {
        Self {
            schema: LEARNING_SCHEMA,
            packs: Vec::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PackRecord {
    pub id: String,
    pub source: String,
    pub imported_at: String,
    #[serde(default)]
    pub artifacts: Vec<ImportedArtifact>,
    #[serde(default)]
    pub rolled_back_at: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ImportedArtifact {
    pub id: String,
    pub revision: u64,
}

fn schema() -> u32 {
    LEARNING_SCHEMA
}

/// Record one successful import in the ledger.
pub fn record_import(h: &Harness, pack_id: &str, source: &Path, imported: &[String]) -> Result<()> {
    let path = LearningPaths::new(h.root()).packs();
    let mut ledger: PackLedger = read_doc(&path)?;
    ledger.packs.push(PackRecord {
        id: pack_id.to_owned(),
        source: source.display().to_string(),
        imported_at: now_rfc3339(),
        artifacts: imported
            .iter()
            .map(|id| ImportedArtifact {
                id: id.clone(),
                revision: 1,
            })
            .collect(),
        rolled_back_at: None,
    });
    write_doc(&path, &ledger)
}

/// Roll back one pack import by rejecting artifacts that are unchanged since
/// import. Modified artifacts are kept and reported through the ledger state.
pub fn rollback(h: &Harness, pack_id: &str) -> Result<String> {
    h.with_exclusive_lock(|| {
        let path = LearningPaths::new(h.root()).packs();
        let mut ledger: PackLedger = read_doc(&path)?;
        let record = ledger
            .packs
            .iter_mut()
            .find(|record| record.id == pack_id)
            .ok_or_else(|| HarnessError::Usage(format!("unknown pack {pack_id}")))?;
        if record.rolled_back_at.is_some() {
            return Err(HarnessError::Refused(format!(
                "{pack_id} was already rolled back"
            )));
        }
        let mut artifacts = read_artifacts(h)?;
        let mut rejected = 0_u32;
        let mut kept = 0_u32;
        for imported in &record.artifacts {
            let Some(artifact) = artifacts.by_id_mut(&imported.id) else {
                continue;
            };
            if artifact.revision != imported.revision {
                kept += 1;
                continue;
            }
            write_history(h, artifact)?;
            artifact.revision = artifact.revision.saturating_add(1);
            artifact.updated_at = now_rfc3339();
            artifact.state = LifecycleState::Rejected;
            artifact.approval = None;
            artifact.quarantine = Some(super::artifact::Quarantine {
                reason: format!("rolled back pack {pack_id}"),
                at: artifact.updated_at.clone(),
                by: super::artifact::Actor::User,
            });
            rejected += 1;
        }
        record.rolled_back_at = Some(now_rfc3339());
        write_artifacts(h, &mut artifacts)?;
        write_doc(&path, &ledger)?;
        Ok(format!(
            "rolled back {pack_id}: {rejected} artifacts rejected, {kept} modified artifacts kept"
        ))
    })
}
