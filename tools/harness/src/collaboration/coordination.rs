//! Ownership intents layered over existing task leases. A lease is the
//! authority; an intent is an early-warning signal that prevents two sessions
//! from starting the same work.

use super::messaging::{Peer, clean, peers};
use serde::Serialize;

use super::{Identity, id_stamp, identity, require_enabled};
use crate::error::{HarnessError, Result};
use crate::learning::sanitize::{similarity, tokens};
use crate::model::WorkIntent;
use crate::store::{Harness, now_rfc3339, plus_seconds};

/// Result of announcing work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnnounceOutcome {
    pub intent_id: String,
    /// Peer intents that overlapped; non-empty only with `force`.
    pub overlaps: Vec<String>,
}

/// One view of peer presence, intents, and unread mail.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct CoordinationStatus {
    pub identity: Identity,
    pub peers: Vec<Peer>,
    pub intents: Vec<WorkIntent>,
    pub unread: usize,
}

fn prune_intents(intents: &mut Vec<WorkIntent>, max: usize, now: &str) -> Result<()> {
    intents.retain(|intent| intent.is_active(now) || intent.released_at.is_some());
    while intents.len() > max {
        let victim = intents
            .iter()
            .enumerate()
            .filter(|(_, intent)| !intent.is_active(now))
            .min_by(|(_, left), (_, right)| left.created_at.cmp(&right.created_at))
            .map(|(index, _)| index);
        match victim {
            Some(index) => {
                intents.remove(index);
            }
            None => {
                return Err(HarnessError::Budget(format!(
                    "collaboration intent cap ({max}) reached with only active intents"
                )));
            }
        }
    }
    Ok(())
}

/// Announce intended work. Overlapping peer work blocks unless `force`.
pub fn announce(
    h: &Harness,
    summary: &str,
    task: Option<String>,
    requirement: Option<String>,
    force: bool,
) -> Result<AnnounceOutcome> {
    require_enabled(h)?;
    let identity = identity(h)?;
    let summary = clean(summary, 500, "summary")?;
    let task = match task {
        Some(task) => Some(clean(&task, 100, "task")?),
        None => None,
    };
    let requirement = match requirement {
        Some(requirement) => Some(clean(&requirement, 100, "requirement")?),
        None => None,
    };
    if summary.is_empty() {
        return Err(HarnessError::Usage("summary is empty".to_owned()));
    }
    let now = now_rfc3339();
    let expires = plus_seconds(h.config_file.collaboration.intent_ttl_secs);
    let threshold = h.config_file.collaboration.similarity_threshold();
    let max = h.config_file.collaboration.max_intents;
    h.mutate_full(|snapshot| {
        if let Some(task_id) = &task
            && snapshot.tasks.by_id(task_id).is_none()
        {
            return Err(HarnessError::Usage(format!("unknown task {task_id}")));
        }
        if let Some(task_id) = &task
            && let Some(task) = snapshot.tasks.by_id(task_id)
            && let Some(lease) = &task.lease
            && lease.session != identity.session
            && crate::store::parse_timestamp(&lease.expires_at)
                .is_some_and(|expires| expires > jiff::Timestamp::now())
        {
            return Err(HarnessError::Blocked(format!(
                "{task_id} is leased by another session"
            )));
        }
        let state = &mut snapshot.state.collaboration;
        prune_intents(&mut state.intents, max, &now)?;
        let summary_tokens = tokens(&summary);
        let overlaps: Vec<String> = state
            .intents
            .iter()
            .filter(|intent| intent.session != identity.session && intent.is_active(&now))
            .filter(|intent| {
                intent
                    .task
                    .as_ref()
                    .is_some_and(|other| Some(other) == task.as_ref())
                    || similarity(&summary_tokens, &tokens(&intent.summary)) >= threshold
            })
            .map(|intent| intent.id.clone())
            .collect();
        if !overlaps.is_empty() && !force {
            let detail = state
                .intents
                .iter()
                .find(|intent| overlaps.contains(&intent.id))
                .map(|intent| {
                    format!(
                        "{} ({}) is working on: {}",
                        intent.agent, intent.session, intent.summary
                    )
                })
                .unwrap_or_else(|| "another session has overlapping work".to_owned());
            return Err(HarnessError::Blocked(format!(
                "duplicate work: {detail}; pass --force only after coordinating"
            )));
        }
        let id = state.next_id("INT", &id_stamp());
        state.intents.push(WorkIntent {
            id: id.clone(),
            session: identity.session.clone(),
            agent: identity.agent.clone(),
            summary,
            task,
            requirement,
            created_at: now.clone(),
            expires_at: expires,
            released_at: None,
        });
        state.updated_at = now;
        Ok(AnnounceOutcome {
            intent_id: id,
            overlaps,
        })
    })
}

/// Release one intent or every active intent of this session.
pub fn release_intent(h: &Harness, intent_id: Option<&str>) -> Result<usize> {
    require_enabled(h)?;
    let identity = identity(h)?;
    let now = now_rfc3339();
    h.mutate_full(|snapshot| {
        let state = &mut snapshot.state.collaboration;
        let mut released = 0;
        for intent in &mut state.intents {
            if intent.session != identity.session || intent.released_at.is_some() {
                continue;
            }
            if intent_id.is_none_or(|id| id == intent.id) {
                intent.released_at = Some(now.clone());
                released += 1;
            }
        }
        if let Some(id) = intent_id
            && released == 0
        {
            return Err(HarnessError::Usage(format!(
                "no active intent {id} owned by this session"
            )));
        }
        state.updated_at = now;
        Ok(released)
    })
}

/// Snapshot of peers, intents, and unread mail.
pub fn status(h: &Harness) -> Result<CoordinationStatus> {
    require_enabled(h)?;
    let identity = identity(h)?;
    let snapshot = h.snapshot_full()?;
    let intents = snapshot
        .state
        .collaboration
        .intents
        .iter()
        .filter(|intent| intent.is_active(&now_rfc3339()))
        .cloned()
        .collect();
    let unread = snapshot
        .state
        .collaboration
        .pending_for(&identity.session, &identity.agent)
        .len();
    Ok(CoordinationStatus {
        peers: peers(h)?,
        identity,
        intents,
        unread,
    })
}

/// Claim a task through the existing lease mechanism.
pub fn claim(h: &Harness, task: &str) -> Result<crate::tasks::StartOutcome> {
    crate::tasks::start(h, Some(task))
}

/// Release this session's task lease.
pub fn release_task(h: &Harness, task: &str) -> Result<String> {
    crate::tasks::release(h, Some(task))
}
