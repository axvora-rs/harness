//! Shared ecosystem board: notes, decisions, and contract changes.
//!
//! Append-only with a monotonic cursor, the same contract the repository-local
//! fabric and Aerial transcripts use. Corrections supersede; entries are never
//! edited in place.

use crate::error::{HarnessError, Result};
use crate::store::{now_rfc3339, sha256_hex};

use super::mail::NotifyOutcome;
use super::session::require_session;
use super::{BoardKind, EcoBoardEntry, Ecosystem};

impl Ecosystem {
    /// Append one entry, returning an existing entry for identical content.
    #[allow(clippy::too_many_arguments)]
    pub fn board_append(
        &self,
        kind: BoardKind,
        session: &str,
        repo: Option<String>,
        summary: &str,
        body: &str,
        refs: Vec<String>,
        supersedes: Option<String>,
    ) -> Result<EcoBoardEntry> {
        if summary.trim().is_empty() {
            return Err(HarnessError::Usage(
                "a board entry needs a non-empty summary".to_owned(),
            ));
        }
        let now = now_rfc3339();
        let id = format!(
            "EB-{}",
            &sha256_hex(
                format!(
                    "{}:{session}:{}:{summary}:{body}:{}:{}",
                    kind.as_str(),
                    repo.as_deref().unwrap_or(""),
                    refs.join(","),
                    supersedes.as_deref().unwrap_or("")
                )
                .as_bytes()
            )[..12]
        );
        self.mutate(|state| {
            let actor = require_session(state, session)?.clone();
            if let Some(repo) = &repo {
                self.authorize_repo(repo)?;
                if &actor.repo != repo {
                    return Err(HarnessError::Refused(format!(
                        "session '{}' is registered to '{}' and cannot post for '{repo}'",
                        actor.session, actor.repo
                    )));
                }
            }
            if let Some(existing) = state.board.iter().find(|entry| entry.id == id) {
                return Ok(existing.clone());
            }
            if let Some(parent) = &supersedes
                && !state.board.iter().any(|entry| &entry.id == parent)
            {
                return Err(HarnessError::Usage(format!(
                    "cannot supersede unknown board entry '{parent}'"
                )));
            }
            let entry = EcoBoardEntry {
                seq: state
                    .board
                    .last()
                    .map_or(1, |entry| entry.seq.saturating_add(1)),
                id,
                kind,
                session: actor.session,
                agent: actor.agent,
                repo,
                summary: summary.to_owned(),
                body: body.to_owned(),
                refs,
                supersedes,
                created_at: now.clone(),
            };
            state.board.push(entry.clone());
            prune_board(&mut state.board, self.config().max_board)?;
            Ok(entry)
        })
    }

    /// Append a contract entry and notify dependent repositories.
    ///
    /// Two transactions on purpose: the board entry is durable even when
    /// notification targets do not exist yet.
    // The contract announcement carries all board, claim, and notify inputs;
    // a request struct would be a speculative abstraction for one caller.
    #[allow(clippy::too_many_arguments)]
    pub fn board_contract_and_notify(
        &self,
        session: &str,
        repo: &str,
        contract: &str,
        summary: &str,
        body: &str,
        refs: Vec<String>,
        notify_all: bool,
    ) -> Result<(EcoBoardEntry, NotifyOutcome)> {
        let entry = self.board_append(
            BoardKind::Contract,
            session,
            Some(repo.to_owned()),
            summary,
            body,
            refs,
            None,
        )?;
        let outcome =
            self.notify_contract_change(session, repo, contract, summary, body, notify_all)?;
        Ok((entry, outcome))
    }

    /// Entries after `since`, oldest first, bounded by `limit`.
    pub fn board_read(&self, since: u64, limit: Option<usize>) -> Result<Vec<EcoBoardEntry>> {
        Ok(self
            .load_state()?
            .board
            .into_iter()
            .filter(|entry| entry.seq > since)
            .take(limit.unwrap_or(usize::MAX))
            .collect())
    }

    /// Current board sequence, usable as the next read cursor.
    pub fn board_revision(&self) -> Result<u64> {
        Ok(self.load_state()?.board.last().map_or(0, |entry| entry.seq))
    }
}

/// Keep the board bounded without dropping entries that something supersedes.
fn prune_board(board: &mut Vec<EcoBoardEntry>, max: usize) -> Result<()> {
    while board.len() > max {
        let referenced: Vec<String> = board
            .iter()
            .filter_map(|entry| entry.supersedes.clone())
            .collect();
        let victim = board
            .iter()
            .enumerate()
            .filter(|(_, entry)| !referenced.iter().any(|id| id == &entry.id))
            .min_by_key(|(_, entry)| entry.seq)
            .map(|(index, _)| index);
        match victim {
            Some(index) => {
                board.remove(index);
            }
            None => {
                return Err(HarnessError::Budget(format!(
                    "ecosystem board cap ({max}) reached with only superseded-chain entries"
                )));
            }
        }
    }
    Ok(())
}
