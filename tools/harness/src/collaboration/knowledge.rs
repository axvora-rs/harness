//! Sharing verified knowledge by reference. Messages carry artifact ids and
//! titles only; content stays in the learning store behind its own retrieval,
//! scope, and approval rules.

use super::messaging;
use crate::error::{HarnessError, Result};
use crate::learning::store::read_artifacts;
use crate::model::{MessageKind, Recipient};
use crate::store::Harness;

fn shared_entries(h: &Harness, artifact_ids: &[String]) -> Result<Vec<(String, String)>> {
    if artifact_ids.is_empty() {
        return Err(HarnessError::Usage(
            "at least one artifact id is required".to_owned(),
        ));
    }
    let store = read_artifacts(h)?;
    let mut entries = Vec::new();
    for id in artifact_ids {
        let artifact = store
            .by_id(id)
            .ok_or_else(|| HarnessError::Usage(format!("unknown artifact {id}")))?;
        if artifact.state != crate::learning::model::LifecycleState::Active {
            return Err(HarnessError::Refused(format!(
                "{id} is {}; only ACTIVE knowledge can be shared",
                artifact.state.as_str()
            )));
        }
        if !artifact.is_visible_to(&h.config.project) {
            return Err(HarnessError::Refused(format!(
                "{id} is scoped to {} and is not visible in {}",
                artifact.scope.label(),
                h.config.project
            )));
        }
        entries.push((artifact.id.clone(), artifact.title.clone()));
    }
    Ok(entries)
}

/// Validate that every id is active and visible in this project.
pub fn validate_shared_artifacts(h: &Harness, artifact_ids: &[String]) -> Result<()> {
    shared_entries(h, artifact_ids).map(|_| ())
}

/// Send a knowledge-share message to a peer or broadcast.
pub fn share(h: &Harness, to: Recipient, artifact_ids: Vec<String>, note: &str) -> Result<String> {
    let entries = shared_entries(h, &artifact_ids)?;
    let mut body = String::from("Shared verified AXVORA knowledge:\\n");
    for (id, title) in &entries {
        body.push_str(&format!("- {id}: {title}\\n"));
    }
    if !note.trim().is_empty() {
        body.push_str("\\n");
        body.push_str(note.trim());
    }
    messaging::send(
        h,
        to,
        MessageKind::KnowledgeShare,
        "Shared verified AXVORA knowledge",
        &body,
        None,
        artifact_ids,
    )
}
