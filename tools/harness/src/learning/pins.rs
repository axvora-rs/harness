//! Pins protect knowledge that is in active use from automatic curator
//! transitions, consolidation, archival, and retention pruning.

use serde::{Deserialize, Serialize};

use super::model::LEARNING_SCHEMA;
use super::store::{LearningPaths, read_doc, write_doc};
use crate::error::Result;
use crate::store::Harness;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PinsFile {
    #[serde(default = "schema")]
    pub schema: u32,
    #[serde(default)]
    pub ids: Vec<String>,
}

fn schema() -> u32 {
    LEARNING_SCHEMA
}

impl Default for PinsFile {
    fn default() -> Self {
        Self {
            schema: LEARNING_SCHEMA,
            ids: Vec::new(),
        }
    }
}

pub fn read(h: &Harness) -> Result<PinsFile> {
    read_doc(&LearningPaths::new(h.root()).pins())
}

pub fn write(h: &Harness, pins: &mut PinsFile) -> Result<()> {
    pins.schema = LEARNING_SCHEMA;
    pins.ids.sort();
    pins.ids.dedup();
    write_doc(&LearningPaths::new(h.root()).pins(), pins)
}

/// Add or remove a pin. Returns whether the set changed.
pub fn set(h: &Harness, artifact_id: &str, pinned: bool) -> Result<bool> {
    h.with_exclusive_lock(|| {
        if pinned
            && super::store::read_artifacts(h)?
                .by_id(artifact_id)
                .is_none()
        {
            return Err(crate::error::HarnessError::Usage(format!(
                "unknown artifact {artifact_id}"
            )));
        }
        let mut pins = read(h)?;
        let changed = if pinned {
            if pins.ids.iter().any(|id| id == artifact_id) {
                false
            } else {
                pins.ids.push(artifact_id.to_owned());
                true
            }
        } else {
            let before = pins.ids.len();
            pins.ids.retain(|id| id != artifact_id);
            pins.ids.len() != before
        };
        write(h, &mut pins)?;
        Ok(changed)
    })
}
