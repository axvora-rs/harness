//! Repository-scoped and ecosystem-scoped claims.
//!
//! Overlap detection ports the static-prefix heuristic from agent-locks
//! (MIT, Copyright (c) 2026 andysfruit021209@gmail.com, commit `a18322e`)
//! `src/lock/globOverlap.ts`: deliberately false-positive-biased, because a
//! missed overlap is two agents editing one file while a false positive only
//! costs a second look.
//!
//! Task leases remain authoritative: a claim never grants task ownership, it
//! only refuses to start while another session holds the lease.

use std::collections::BTreeMap;
use std::io::ErrorKind;

use jiff::Timestamp;

use crate::collaboration::id_stamp;
use crate::error::{HarnessError, Result};
use crate::model::TasksFile;
use crate::store::{now_rfc3339, parse_json_file, parse_timestamp, plus_seconds};

use super::session::{liveness, require_session};
use super::{ClaimKind, EcoClaim, Ecosystem, Liveness, MAX_CLAIM_TTL_SECS};

/// Parameters for acquiring a claim.
#[derive(Clone, Debug)]
pub struct ClaimRequest {
    /// Acting session.
    pub session: String,
    /// `Some(repo)` for repository scope, `None` for ecosystem scope.
    pub repo: Option<String>,
    /// What is protected.
    pub kind: ClaimKind,
    /// Glob patterns or exact ids.
    pub scope: Vec<String>,
    /// Why it is held.
    pub reason: String,
    /// Optional TTL; defaults to the ecosystem policy.
    pub ttl_secs: Option<u64>,
    /// Reclaim from an owner proven not live.
    pub takeover: bool,
}

impl ClaimRequest {
    /// Build a request with the default kind and TTL.
    pub fn new(session: impl Into<String>, scope: Vec<String>) -> Self {
        Self {
            session: session.into(),
            repo: None,
            kind: ClaimKind::File,
            scope,
            reason: String::new(),
            ttl_secs: None,
            takeover: false,
        }
    }
}

impl Ecosystem {
    /// Acquire a claim or fail closed on a conflict.
    pub fn acquire_claim(&self, request: &ClaimRequest) -> Result<EcoClaim> {
        if request.scope.is_empty() {
            return Err(HarnessError::Usage(
                "a claim needs at least one scope pattern".to_owned(),
            ));
        }
        for pattern in &request.scope {
            validate_scope(pattern)?;
        }
        let ttl = request.ttl_secs.unwrap_or(self.config().claim_ttl_secs);
        if ttl == 0 || ttl > MAX_CLAIM_TTL_SECS {
            return Err(HarnessError::Usage(format!(
                "claim ttl must be within 1..={MAX_CLAIM_TTL_SECS}"
            )));
        }
        let now = now_rfc3339();
        let now_ts = parse_timestamp(&now).unwrap_or_else(Timestamp::now);
        self.mutate(|state| {
            let actor = require_session(state, &request.session)?.clone();
            match &request.repo {
                Some(repo) => {
                    self.authorize_repo(repo)?;
                    if &actor.repo != repo {
                        return Err(HarnessError::Refused(format!(
                            "session '{}' is registered to '{}' and cannot claim '{repo}'",
                            actor.session, actor.repo
                        )));
                    }
                }
                None if !actor.ecosystem_scope => {
                    return Err(HarnessError::Refused(format!(
                        "session '{}' is not registered for ecosystem-wide claims",
                        actor.session
                    )));
                }
                None => {}
            }
            if request.kind == ClaimKind::Task
                && let Some(repo) = &request.repo
            {
                check_task_leases(self, repo, &request.scope, &request.session, now_ts)?;
            }

            let liveness_by_session: BTreeMap<String, Liveness> = state
                .sessions
                .values()
                .map(|session| {
                    (
                        session.session.clone(),
                        liveness(session, now_ts, self.config()),
                    )
                })
                .collect();
            let mut conflicts: Vec<String> = Vec::new();
            let mut existing: Option<String> = None;
            for claim in &mut state.claims {
                if claim.released_at.is_some() {
                    continue;
                }
                if parse_timestamp(&claim.expires_at).is_some_and(|expires| expires <= now_ts) {
                    claim.released_at = Some(now.clone());
                    continue;
                }
                if !scopes_overlap(&request.scope, &claim.scope) {
                    continue;
                }
                let same_space = match (&request.repo, &claim.repo) {
                    (Some(left), Some(right)) => left == right,
                    _ => true,
                };
                if !same_space {
                    continue;
                }
                if claim.session == request.session && claim.kind == request.kind {
                    claim.expires_at = plus_seconds(ttl);
                    claim.heartbeat_at = now.clone();
                    existing = Some(claim.id.clone());
                    continue;
                }
                let owner_live = liveness_by_session
                    .get(&claim.session)
                    .copied()
                    .unwrap_or(Liveness::Gone);
                if !owner_live.blocks_reclaim() && request.takeover {
                    claim.released_at = Some(now.clone());
                    claim.recovered_from = Some(claim.session.clone());
                    continue;
                }
                let hint = if owner_live.blocks_reclaim() {
                    ""
                } else {
                    ", owner not live"
                };
                conflicts.push(format!("{} ({}{hint})", claim.id, claim.session));
            }
            if let Some(id) = existing {
                let claim = state
                    .claims
                    .iter()
                    .find(|claim| claim.id == id)
                    .cloned()
                    .ok_or_else(|| HarnessError::State("claim disappeared".to_owned()))?;
                return Ok(claim);
            }
            if !conflicts.is_empty() {
                conflicts.truncate(5);
                return Err(HarnessError::Blocked(format!(
                    "claim conflict for [{}]: {}",
                    request.scope.join(", "),
                    conflicts.join(", ")
                )));
            }
            let id = state.coordination.next_id("ECL", &id_stamp());
            let claim = EcoClaim {
                id,
                session: request.session.clone(),
                agent: actor.agent,
                repo: request.repo.clone(),
                kind: request.kind,
                scope: request.scope.clone(),
                reason: request.reason.clone(),
                created_at: now.clone(),
                heartbeat_at: now.clone(),
                expires_at: plus_seconds(ttl),
                released_at: None,
                recovered_from: None,
            };
            state.claims.push(claim.clone());
            prune_claims(&mut state.claims, self.config().max_claims, &now)?;
            Ok(claim)
        })
    }

    /// Release a claim owned by `session`.
    pub fn release_claim(&self, id: &str, session: &str) -> Result<EcoClaim> {
        self.mutate(|state| {
            let claim = state
                .claims
                .iter_mut()
                .find(|claim| claim.id == id)
                .ok_or_else(|| HarnessError::Usage(format!("unknown claim '{id}'")))?;
            if claim.session != session {
                return Err(HarnessError::Refused(format!(
                    "claim '{id}' is owned by '{}'",
                    claim.session
                )));
            }
            if claim.released_at.is_none() {
                claim.released_at = Some(now_rfc3339());
            }
            Ok(claim.clone())
        })
    }

    /// Extend a claim owned by `session`.
    pub fn heartbeat_claim(&self, id: &str, session: &str) -> Result<EcoClaim> {
        let ttl = self.config().claim_ttl_secs;
        self.mutate(|state| {
            let claim = state
                .claims
                .iter_mut()
                .find(|claim| claim.id == id)
                .ok_or_else(|| HarnessError::Usage(format!("unknown claim '{id}'")))?;
            if claim.session != session {
                return Err(HarnessError::Refused(format!(
                    "claim '{id}' is owned by '{}'",
                    claim.session
                )));
            }
            if claim.released_at.is_some() {
                return Err(HarnessError::Refused(format!(
                    "claim '{id}' is no longer active"
                )));
            }
            claim.heartbeat_at = now_rfc3339();
            claim.expires_at = plus_seconds(ttl);
            Ok(claim.clone())
        })
    }

    /// Claims, active only by default.
    pub fn claims(&self, include_inactive: bool) -> Result<Vec<EcoClaim>> {
        let now = now_rfc3339();
        Ok(self
            .load_state()?
            .claims
            .into_iter()
            .filter(|claim| include_inactive || claim.is_active(&now))
            .collect())
    }
}

fn validate_scope(pattern: &str) -> Result<()> {
    if pattern.is_empty() || pattern.len() > 256 || pattern.chars().any(char::is_control) {
        return Err(HarnessError::Usage(format!(
            "invalid scope pattern '{pattern}': 1..=256 printable characters"
        )));
    }
    Ok(())
}

/// Refuse when another session holds the task lease.
fn check_task_leases(
    ecosystem: &Ecosystem,
    repo: &str,
    scope: &[String],
    session: &str,
    now: Timestamp,
) -> Result<()> {
    let path = ecosystem
        .repo_path(repo)?
        .join(".harness")
        .join("tasks.json");
    let tasks: TasksFile = match parse_json_file(&path) {
        Ok(tasks) => tasks,
        Err(HarnessError::Io(error)) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    for task in &tasks.tasks {
        if !scope.iter().any(|item| item == &task.id) {
            continue;
        }
        if let Some(lease) = &task.lease {
            let expired = parse_timestamp(&lease.expires_at).is_some_and(|end| end <= now);
            if !expired && lease.session != session {
                return Err(HarnessError::Blocked(format!(
                    "task {} is leased by another session",
                    task.id
                )));
            }
        }
    }
    Ok(())
}

/// Bound the claim log: release expired claims first, then drop the oldest
/// released record. Refuse to silently drop active claims.
fn prune_claims(claims: &mut Vec<EcoClaim>, max: usize, now: &str) -> Result<()> {
    for claim in claims.iter_mut() {
        if claim.released_at.is_none() && claim.expires_at.as_str() <= now {
            claim.released_at = Some(now.to_owned());
        }
    }
    while claims.len() > max {
        let victim = claims
            .iter()
            .enumerate()
            .filter(|(_, claim)| claim.released_at.is_some())
            .min_by(|(_, left), (_, right)| left.expires_at.cmp(&right.expires_at))
            .map(|(index, _)| index);
        match victim {
            Some(index) => {
                claims.remove(index);
            }
            None => {
                return Err(HarnessError::Budget(format!(
                    "ecosystem claim cap ({max}) reached with only active claims"
                )));
            }
        }
    }
    Ok(())
}

const SPECIAL_CHARS: [char; 10] = ['*', '?', '[', ']', '{', '}', '(', ')', '!', ','];

fn static_prefix(pattern: &str) -> &str {
    match pattern.find(|character: char| SPECIAL_CHARS.contains(&character)) {
        Some(index) => &pattern[..index],
        None => pattern,
    }
}

/// True when two glob patterns plausibly overlap.
pub(crate) fn patterns_overlap(left: &str, right: &str) -> bool {
    if left == right {
        return true;
    }
    let left_prefix = static_prefix(left);
    let right_prefix = static_prefix(right);
    if left_prefix.starts_with(right_prefix) || right_prefix.starts_with(left_prefix) {
        return true;
    }
    // Conservative stand-in for upstream's minimatch fallback: group syntax
    // can cross a disagreeing prefix, so never report "no overlap" for it.
    left.contains(['(', '{']) || right.contains(['(', '{'])
}

/// True when any pattern in `left` overlaps any pattern in `right`.
pub(crate) fn scopes_overlap(left: &[String], right: &[String]) -> bool {
    left.iter()
        .any(|a| right.iter().any(|b| patterns_overlap(a, b)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn exact_paths_and_nested_globs_overlap() {
        assert!(patterns_overlap("src/lib.rs", "src/lib.rs"));
        assert!(patterns_overlap("src/**", "src/lib.rs"));
        assert!(patterns_overlap("src/**", "src/tasks/**"));
        assert!(patterns_overlap("*.rs", "anything/at/all.rs"));
    }

    #[test]
    fn disjoint_packages_do_not_overlap() {
        assert!(!patterns_overlap("packages/foo/**", "packages/bar/**"));
        assert!(!scopes_overlap(
            &scope(&["runtime/**"]),
            &scope(&["harness/**"])
        ));
    }

    #[test]
    fn group_syntax_is_conservatively_overlapping() {
        assert!(patterns_overlap("src/+(foo|bar)/**", "src/foo/util.rs"));
    }
}
