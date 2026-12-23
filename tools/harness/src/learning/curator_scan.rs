//! Deterministic duplicate and contradiction scanning for the curator.

use std::collections::{BTreeMap, BTreeSet};

use super::artifact::{ArtifactKind, KnowledgeArtifact};
use super::model::LifecycleState;
use super::sanitize::{canonical, similarity, tokens};

#[derive(Clone, Debug)]
pub(super) struct Duplicate {
    pub(super) loser: String,
    pub(super) winner: String,
    pub(super) conflict: bool,
}

fn preference(left: &KnowledgeArtifact, right: &KnowledgeArtifact) -> std::cmp::Ordering {
    state_rank(left.state)
        .cmp(&state_rank(right.state))
        .then_with(|| {
            left.effectiveness
                .applications
                .cmp(&right.effectiveness.applications)
        })
        .then_with(|| {
            left.provenance
                .evidence_ids
                .len()
                .cmp(&right.provenance.evidence_ids.len())
        })
        .then_with(|| left.updated_at.cmp(&right.updated_at))
        .then_with(|| right.id.cmp(&left.id))
}

fn state_rank(state: LifecycleState) -> u8 {
    match state {
        LifecycleState::Active => 8,
        LifecycleState::Approved => 7,
        LifecycleState::Validated => 6,
        LifecycleState::Candidate => 5,
        LifecycleState::Stale => 4,
        LifecycleState::Quarantined => 3,
        LifecycleState::Observed => 2,
        LifecycleState::Superseded => 1,
        LifecycleState::Rejected | LifecycleState::Archived => 0,
    }
}

pub(super) fn find_duplicates(artifacts: &[KnowledgeArtifact], threshold: f32) -> Vec<Duplicate> {
    let mut duplicates = Vec::new();
    let mut consumed = BTreeSet::new();
    for (index, left) in artifacts.iter().enumerate() {
        if left.state.is_terminal() || consumed.contains(&left.id) {
            continue;
        }
        for right in artifacts.iter().skip(index + 1) {
            if right.state.is_terminal()
                || consumed.contains(&right.id)
                || left.kind != right.kind
                || left.scope != right.scope
            {
                continue;
            }
            if left.kind == ArtifactKind::Skill {
                let left_target = left.skill.as_ref().map(|skill| skill.target.as_str());
                let right_target = right.skill.as_ref().map(|skill| skill.target.as_str());
                if left_target != right_target {
                    continue;
                }
            }
            let title_similarity = similarity(&tokens(&left.title), &tokens(&right.title));
            if title_similarity < threshold {
                continue;
            }
            let (winner, loser) = if preference(left, right).is_ge() {
                (left, right)
            } else {
                (right, left)
            };
            let content_similarity = similarity(&tokens(&left.content), &tokens(&right.content));
            let subsumed = canonical(&left.content).contains(&canonical(&right.content))
                || canonical(&right.content).contains(&canonical(&left.content));
            let conflict = content_similarity < threshold && !subsumed;
            consumed.insert(loser.id.clone());
            duplicates.push(Duplicate {
                loser: loser.id.clone(),
                winner: winner.id.clone(),
                conflict,
            });
        }
    }
    duplicates
}

pub(super) fn find_contradictions(artifacts: &[KnowledgeArtifact]) -> BTreeMap<String, String> {
    let mut reasons = BTreeMap::new();
    let facts: Vec<&KnowledgeArtifact> = artifacts
        .iter()
        .filter(|artifact| {
            artifact.kind == ArtifactKind::Fact
                && !matches!(
                    artifact.state,
                    LifecycleState::Rejected
                        | LifecycleState::Archived
                        | LifecycleState::Superseded
                        | LifecycleState::Quarantined
                )
        })
        .collect();
    for (index, left) in facts.iter().enumerate() {
        for right in facts.iter().skip(index + 1) {
            let subject_similarity = similarity(&tokens(&left.title), &tokens(&right.title));
            if subject_similarity < 0.6 || canonical(&left.content) == canonical(&right.content) {
                continue;
            }
            reasons
                .entry(left.id.clone())
                .or_insert_with(|| format!("contradicts {} for the same subject", right.id));
            reasons
                .entry(right.id.clone())
                .or_insert_with(|| format!("contradicts {} for the same subject", left.id));
        }
    }
    reasons
}
