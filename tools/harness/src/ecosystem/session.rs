//! Cross-repository session registration, heartbeat, liveness, and recovery.

use jiff::Timestamp;
use serde::Serialize;

use crate::error::{HarnessError, Result};
use crate::store::{now_rfc3339, parse_timestamp};

use super::{EcoConfig, EcoSession, Ecosystem, EcosystemState, Liveness, SessionStatus, safe_name};

/// Derive liveness from `last_seen`; stored status is never trusted.
pub fn liveness(session: &EcoSession, now: Timestamp, config: &EcoConfig) -> Liveness {
    if session.status == SessionStatus::Left {
        return Liveness::Gone;
    }
    let Some(seen) = parse_timestamp(&session.last_seen) else {
        return Liveness::Offline;
    };
    let age = now.duration_since(seen).as_secs().max(0);
    if age <= config.stale_after_secs {
        Liveness::Live
    } else if age <= config.offline_after_secs {
        Liveness::Stale
    } else {
        Liveness::Offline
    }
}

/// One session plus its derived liveness and claim count.
#[derive(Clone, Debug, Serialize)]
pub struct SessionView {
    pub session: String,
    pub agent: String,
    pub repo: String,
    pub status: SessionStatus,
    pub ecosystem_scope: bool,
    pub last_seen: String,
    pub liveness: Liveness,
    pub active_claims: usize,
}

/// Outcome of stale-session recovery.
#[derive(Clone, Debug, Default, Serialize)]
pub struct RecoveryReport {
    pub dry_run: bool,
    /// Sessions inside the stale window (reported, never reclaimed).
    pub stale_sessions: Vec<String>,
    /// Sessions considered dead and marked left (or that would be, when dry).
    pub recovered_sessions: Vec<String>,
    /// Claims released (or that would be, when dry).
    pub released_claims: Vec<String>,
}

impl Ecosystem {
    /// Register or refresh this session for `repo`.
    pub fn register(
        &self,
        session: &str,
        agent: &str,
        repo: &str,
        ecosystem_scope: bool,
    ) -> Result<EcoSession> {
        safe_name(session)?;
        safe_name(agent)?;
        self.authorize_repo(repo)?;
        let now = now_rfc3339();
        self.mutate(|state| {
            if let Some(existing) = state.sessions.get_mut(session) {
                if existing.repo != repo {
                    return Err(HarnessError::Refused(format!(
                        "session '{session}' is registered to repository '{}'; leave it first",
                        existing.repo
                    )));
                }
                if existing.agent != agent || (ecosystem_scope && !existing.ecosystem_scope) {
                    return Err(HarnessError::Refused(
                        "registered session identity and scope cannot be changed".to_owned(),
                    ));
                }
                existing.status = SessionStatus::Active;
                existing.last_seen = now.clone();
                existing.heartbeat_seq = existing.heartbeat_seq.saturating_add(1);
                return Ok(existing.clone());
            }
            let registered = EcoSession {
                session: session.to_owned(),
                agent: agent.to_owned(),
                repo: repo.to_owned(),
                status: SessionStatus::Active,
                ecosystem_scope,
                started_at: now.clone(),
                last_seen: now,
                heartbeat_seq: 1,
            };
            state
                .sessions
                .insert(session.to_owned(), registered.clone());
            Ok(registered)
        })
    }

    /// Refresh one session's heartbeat.
    pub fn heartbeat(&self, session: &str) -> Result<EcoSession> {
        self.mutate(|state| {
            let entry = state.sessions.get_mut(session).ok_or_else(|| {
                HarnessError::Usage(format!(
                    "session '{session}' is not registered in this ecosystem"
                ))
            })?;
            if entry.status == SessionStatus::Left {
                return Err(HarnessError::Refused(format!(
                    "session '{session}' has left; register again to rejoin"
                )));
            }
            entry.status = SessionStatus::Active;
            entry.last_seen = now_rfc3339();
            entry.heartbeat_seq = entry.heartbeat_seq.saturating_add(1);
            Ok(entry.clone())
        })
    }

    /// Leave the ecosystem, releasing this session's claims.
    pub fn leave(&self, session: &str) -> Result<usize> {
        let now = now_rfc3339();
        self.mutate(|state| {
            let entry = state.sessions.get_mut(session).ok_or_else(|| {
                HarnessError::Usage(format!(
                    "session '{session}' is not registered in this ecosystem"
                ))
            })?;
            entry.status = SessionStatus::Left;
            entry.last_seen = now.clone();
            let mut released = 0;
            for claim in &mut state.claims {
                if claim.session == session && claim.released_at.is_none() {
                    claim.released_at = Some(now.clone());
                    released += 1;
                }
            }
            Ok(released)
        })
    }

    /// All sessions with derived liveness.
    pub fn sessions(&self) -> Result<Vec<SessionView>> {
        let state = self.load_state()?;
        let now = Timestamp::now();
        let now_text = now_rfc3339();
        let mut views: Vec<SessionView> = state
            .sessions
            .values()
            .map(|session| SessionView {
                session: session.session.clone(),
                agent: session.agent.clone(),
                repo: session.repo.clone(),
                status: session.status,
                ecosystem_scope: session.ecosystem_scope,
                last_seen: session.last_seen.clone(),
                liveness: liveness(session, now, self.config()),
                active_claims: state
                    .claims
                    .iter()
                    .filter(|claim| claim.session == session.session && claim.is_active(&now_text))
                    .count(),
            })
            .collect();
        views.sort_by(|left, right| {
            left.repo
                .cmp(&right.repo)
                .then_with(|| left.agent.cmp(&right.agent))
                .then_with(|| left.session.cmp(&right.session))
        });
        Ok(views)
    }

    /// Reclaim claims from sessions proven dead (offline or gone).
    ///
    /// Stale sessions are reported but never reclaimed: being slow is not
    /// proof of being dead.
    pub fn recover(&self, dry_run: bool) -> Result<RecoveryReport> {
        let now = Timestamp::now();
        let now_text = now_rfc3339();
        self.mutate(|state| {
            let mut report = RecoveryReport {
                dry_run,
                ..RecoveryReport::default()
            };
            let mut dead = Vec::new();
            for session in state.sessions.values() {
                match liveness(session, now, self.config()) {
                    Liveness::Stale => report.stale_sessions.push(session.session.clone()),
                    Liveness::Offline | Liveness::Gone => dead.push(session.session.clone()),
                    Liveness::Live => {}
                }
            }
            report.recovered_sessions = dead.clone();
            for claim in &state.claims {
                if dead.contains(&claim.session) && claim.released_at.is_none() {
                    report.released_claims.push(claim.id.clone());
                }
            }
            if dry_run {
                return Ok(report);
            }
            for session_id in &dead {
                if let Some(entry) = state.sessions.get_mut(session_id)
                    && entry.status != SessionStatus::Left
                {
                    entry.status = SessionStatus::Left;
                }
            }
            for claim in &mut state.claims {
                if dead.contains(&claim.session) && claim.released_at.is_none() {
                    claim.released_at = Some(now_text.clone());
                    claim.recovered_from = Some(claim.session.clone());
                }
            }
            Ok(report)
        })
    }
}

/// Resolve a registered, non-left session or explain why it cannot act.
pub(crate) fn require_session<'a>(
    state: &'a EcosystemState,
    session: &str,
) -> Result<&'a EcoSession> {
    match state.sessions.get(session) {
        Some(entry) if entry.status != SessionStatus::Left => Ok(entry),
        Some(_) => Err(HarnessError::Refused(format!(
            "session '{session}' has left the ecosystem"
        ))),
        None => Err(HarnessError::Usage(format!(
            "session '{session}' is not registered in this ecosystem"
        ))),
    }
}
