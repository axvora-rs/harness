//! Lifecycle-priority pruning that keeps learning storage bounded without
//! discarding live knowledge.

use std::fs;

use super::artifact::ArtifactStore;
use super::model::LifecycleState;
use super::store::{ExperienceStore, LearningPaths};
use crate::error::HarnessError;
use crate::error::Result;
use crate::store::Harness;

pub(super) fn prune_experiences(store: &mut ExperienceStore, cap: usize) -> Result<()> {
    while store.experiences.len() > cap {
        let victim = store
            .experiences
            .iter()
            .enumerate()
            .filter(|(_, experience)| {
                matches!(
                    experience.state,
                    LifecycleState::Observed
                        | LifecycleState::Rejected
                        | LifecycleState::Superseded
                        | LifecycleState::Archived
                        | LifecycleState::Stale
                )
            })
            .min_by(|(_, left), (_, right)| left.created_at.cmp(&right.created_at))
            .map(|(index, _)| index);
        match victim {
            Some(index) => {
                store.experiences.remove(index);
            }
            None => {
                return Err(HarnessError::Budget(format!(
                    "learning experience cap ({cap}) reached with only live records; run `axvora-harness learn curator`"
                )));
            }
        }
    }
    Ok(())
}

pub(super) fn prune_artifacts(h: &Harness, store: &mut ArtifactStore, cap: usize) -> Result<()> {
    while store.artifacts.len() > cap {
        let victim = store
            .artifacts
            .iter()
            .enumerate()
            .filter(|(_, artifact)| {
                matches!(
                    artifact.state,
                    LifecycleState::Rejected
                        | LifecycleState::Superseded
                        | LifecycleState::Archived
                )
            })
            .min_by(|(_, left), (_, right)| left.updated_at.cmp(&right.updated_at))
            .map(|(index, _)| index);
        match victim {
            Some(index) => {
                let removed = store.artifacts.remove(index);
                let _ = fs::remove_dir_all(LearningPaths::new(h.root()).history_dir(&removed.id));
            }
            None => {
                return Err(HarnessError::Budget(format!(
                    "learning artifact cap ({cap}) reached with only live records; run `axvora-harness learn curator`"
                )));
            }
        }
    }
    Ok(())
}
