//! Cross-repository durable messaging and dependency-aware notifications.
//!
//! The mailbox is the existing [`CollaborationState`] record log (Aerial MIT
//! mailbox replay), shared at ecosystem scope. Only coordination messages
//! live here; repository tasks and evidence never move.

use std::collections::BTreeSet;
use std::io::ErrorKind;

use serde::Deserialize;

use crate::collaboration::{id_stamp, retention_cutoff};
use crate::error::{HarnessError, Result};
use crate::learning::sanitize::sanitize_text;
use crate::model::{FabricMessage, MailboxRecord, MessageKind, PendingMessage, Recipient};
use crate::store::{now_rfc3339, parse_json_file};

use super::session::require_session;
use super::{EcoConfig, EcoSession, Ecosystem, EcosystemState, SessionStatus};

/// Longest accepted message body.
pub const MAX_BODY_CHARS: usize = 4_000;

/// One notification fan-out result.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct NotifyOutcome {
    /// Repositories whose sessions should hear about the change.
    pub dependents: Vec<String>,
    /// Sessions that received a new message.
    pub delivered: Vec<String>,
    /// Sessions already holding an identical notification.
    pub skipped: Vec<String>,
}

fn clean(value: &str, max: usize, field: &str) -> Result<String> {
    let sanitized = sanitize_text(value, max);
    if sanitized.truncated {
        return Err(HarnessError::Usage(format!(
            "{field} exceeds the {max}-character bound"
        )));
    }
    if sanitized.redactions > 0 {
        return Err(HarnessError::Usage(format!(
            "{field} contains secret or personal data; remove it before sending"
        )));
    }
    Ok(sanitized.text.trim().to_owned())
}

impl Ecosystem {
    /// Send one coordination message from a registered session.
    #[allow(clippy::too_many_arguments)]
    pub fn send(
        &self,
        from_session: &str,
        to: Recipient,
        kind: MessageKind,
        subject: &str,
        body: &str,
        related_task: Option<String>,
        artifact_ids: Vec<String>,
        goal: Option<String>,
    ) -> Result<String> {
        let subject = clean(subject, 200, "subject")?;
        if subject.is_empty() {
            return Err(HarnessError::Usage("subject is empty".to_owned()));
        }
        let body = clean(body, MAX_BODY_CHARS, "body")?;
        self.mutate(|state| {
            let actor = require_session(state, from_session)?.clone();
            if let Some(goal) = &goal {
                validate_goal(self, &actor.repo, goal)?;
            }
            enqueue(
                state,
                &actor,
                to,
                kind,
                subject,
                body,
                related_task,
                artifact_ids,
                goal,
                self.config(),
            )
        })
    }

    /// Pending messages for `session`; with `ack`, mark them read and acked in
    /// the same transaction.
    pub fn inbox(
        &self,
        session: &str,
        include_read: bool,
        ack: bool,
    ) -> Result<Vec<PendingMessage>> {
        if !ack {
            let state = self.load_state()?;
            return pending(&state, session, include_read, self.config());
        }
        self.mutate(|state| {
            let shown = pending(state, session, include_read, self.config())?;
            if !shown.is_empty() {
                settle(state, session, &shown, true, self.config())?;
            }
            Ok(shown)
        })
    }

    /// Acknowledge messages pending for `session`.
    pub fn ack_messages(&self, session: &str, ids: &[String]) -> Result<usize> {
        self.settle_ids(session, ids, true)
    }

    /// Mark messages read without acknowledging them.
    pub fn mark_read(&self, session: &str, ids: &[String]) -> Result<usize> {
        self.settle_ids(session, ids, false)
    }

    fn settle_ids(&self, session: &str, ids: &[String], ack: bool) -> Result<usize> {
        if ids.is_empty() {
            return Ok(0);
        }
        self.mutate(|state| {
            let agent = agent_of(state, session)?;
            let pending_all = state.coordination.pending_for(session, &agent);
            for id in ids {
                if !pending_all.iter().any(|entry| &entry.message.id == id) {
                    return Err(HarnessError::Refused(format!(
                        "message {id} is not pending for this session"
                    )));
                }
            }
            let shown: Vec<PendingMessage> = pending_all
                .into_iter()
                .filter(|entry| ids.contains(&entry.message.id))
                .collect();
            settle(state, session, &shown, ack, self.config())?;
            Ok(ids.len())
        })
    }

    /// Notify sessions in repositories that depend on `changed_repo`.
    ///
    /// Dependencies come from the generated `ecosystem.json` graph when it is
    /// present. `notify_all` deliberately fans out to every other repository.
    #[allow(clippy::too_many_arguments)]
    pub fn notify_contract_change(
        &self,
        from_session: &str,
        changed_repo: &str,
        contract: &str,
        summary: &str,
        body: &str,
        notify_all: bool,
    ) -> Result<NotifyOutcome> {
        self.authorize_repo(changed_repo)?;
        let subject = clean(
            &format!("contract change: {changed_repo}/{contract}"),
            200,
            "subject",
        )?;
        let summary = clean(summary, 500, "summary")?;
        let body = clean(body, MAX_BODY_CHARS, "body")?;
        let dependents = if notify_all {
            let mut repos: BTreeSet<String> = self
                .sessions()?
                .into_iter()
                .map(|session| session.repo)
                .collect();
            repos.insert(changed_repo.to_owned());
            repos.remove(changed_repo);
            repos.into_iter().collect()
        } else {
            self.dependents_of(changed_repo)?
        };
        let mut outcome = NotifyOutcome {
            dependents: dependents.clone(),
            ..NotifyOutcome::default()
        };
        self.mutate(|state| {
            let actor = require_session(state, from_session)?.clone();
            let targets: Vec<EcoSession> = state
                .sessions
                .values()
                .filter(|session| session.status != SessionStatus::Left)
                .filter(|session| dependents.contains(&session.repo))
                .filter(|session| session.session != actor.session)
                .cloned()
                .collect();
            let full_body = if body.is_empty() {
                summary.clone()
            } else {
                format!("{summary}\n\n{body}")
            };
            for target in targets {
                let recipient = Recipient::Session {
                    session: target.session.clone(),
                };
                let duplicate = state.coordination.records.iter().any(|record| {
                    matches!(record, MailboxRecord::Message { message }
                        if message.subject == subject
                            && message.body == full_body
                            && message.to == recipient)
                });
                if duplicate {
                    outcome.skipped.push(target.session);
                    continue;
                }
                enqueue(
                    state,
                    &actor,
                    recipient,
                    MessageKind::Decision,
                    subject.clone(),
                    full_body.clone(),
                    None,
                    Vec::new(),
                    None,
                    self.config(),
                )?;
                outcome.delivered.push(target.session);
            }
            Ok(outcome)
        })
    }

    /// Repositories that depend on `repo`, from the generated graph.
    pub fn dependents_of(&self, repo: &str) -> Result<Vec<String>> {
        #[derive(Deserialize)]
        struct Graph {
            #[serde(default)]
            workspace_edges: Vec<Edge>,
        }
        #[derive(Deserialize)]
        struct Edge {
            from_repository: String,
            to_repository: String,
        }
        let path = self.root().join("ecosystem.json");
        match parse_json_file::<Graph>(&path) {
            Ok(graph) => {
                let mut repos = BTreeSet::new();
                for edge in graph.workspace_edges {
                    if edge.to_repository == repo {
                        repos.insert(edge.from_repository);
                    }
                }
                Ok(repos.into_iter().collect())
            }
            Err(HarnessError::Io(error)) if error.kind() == ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }
}

fn agent_of(state: &EcosystemState, session: &str) -> Result<String> {
    Ok(require_session(state, session)?.agent.clone())
}

/// A goal reference must name a goal in the sender's own repository, so the
/// ecosystem cannot invent work the goal engine does not know about.
fn validate_goal(ecosystem: &Ecosystem, repo: &str, goal: &str) -> Result<()> {
    let path = ecosystem
        .repo_path(repo)?
        .join(".harness")
        .join("state.json");
    let state: crate::model::StateFile = parse_json_file(&path)?;
    if state.goals.goals.iter().any(|entry| entry.id == goal) {
        Ok(())
    } else {
        Err(HarnessError::Usage(format!(
            "unknown goal '{goal}' in repository '{repo}'"
        )))
    }
}

fn pending(
    state: &EcosystemState,
    session: &str,
    include_read: bool,
    config: &EcoConfig,
) -> Result<Vec<PendingMessage>> {
    let agent = agent_of(state, session)?;
    Ok(state
        .coordination
        .pending_for(session, &agent)
        .into_iter()
        .filter(|entry| include_read || !entry.read)
        .take(config.inbox_limit)
        .collect())
}

/// Record read/ack markers for exactly the shown messages.
fn settle(
    state: &mut EcosystemState,
    session: &str,
    shown: &[PendingMessage],
    ack: bool,
    config: &EcoConfig,
) -> Result<()> {
    let now = now_rfc3339();
    for entry in shown {
        state.coordination.records.push(MailboxRecord::Read {
            id: entry.message.id.clone(),
            by: session.to_owned(),
        });
        if ack {
            state.coordination.records.push(MailboxRecord::Ack {
                id: entry.message.id.clone(),
                by: session.to_owned(),
            });
        }
    }
    state
        .coordination
        .prune(config.max_records, &retention_cutoff(config.retention_days));
    state.coordination.updated_at = now;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn enqueue(
    state: &mut EcosystemState,
    actor: &EcoSession,
    to: Recipient,
    kind: MessageKind,
    subject: String,
    body: String,
    related_task: Option<String>,
    artifact_ids: Vec<String>,
    goal: Option<String>,
    config: &EcoConfig,
) -> Result<String> {
    validate_recipient(state, &to, &actor.session)?;
    let now = now_rfc3339();
    let id = state.coordination.next_id("EMSG", &id_stamp());
    state.coordination.records.push(MailboxRecord::Message {
        message: Box::new(FabricMessage {
            id: id.clone(),
            from_session: actor.session.clone(),
            from_agent: actor.agent.clone(),
            to,
            kind,
            subject,
            body,
            created_at: now.clone(),
            related_task,
            artifact_ids,
            reply_to: None,
            goal,
        }),
    });
    state
        .coordination
        .prune(config.max_records, &retention_cutoff(config.retention_days));
    state.coordination.updated_at = now;
    Ok(id)
}

fn validate_recipient(state: &EcosystemState, to: &Recipient, sender: &str) -> Result<()> {
    match to {
        Recipient::Broadcast => Ok(()),
        Recipient::Agent { agent } => {
            let matches: Vec<&EcoSession> = state
                .sessions
                .values()
                .filter(|session| session.agent == *agent && session.status != SessionStatus::Left)
                .collect();
            match matches.len() {
                0 => Err(HarnessError::Usage(format!(
                    "unknown agent recipient {agent:?}"
                ))),
                1 if matches[0].session == sender => {
                    Err(HarnessError::Usage("cannot message yourself".to_owned()))
                }
                1 => Ok(()),
                _ => Err(HarnessError::Usage(format!(
                    "agent {agent:?} is ambiguous across repositories; address session:<id>"
                ))),
            }
        }
        Recipient::Session { session } => match state.sessions.get(session) {
            Some(target) if target.session == sender => {
                Err(HarnessError::Usage("cannot message yourself".to_owned()))
            }
            Some(target) if target.status == SessionStatus::Left => Err(HarnessError::Usage(
                format!("session {session:?} has left the ecosystem"),
            )),
            Some(_) => Ok(()),
            None => Err(HarnessError::Usage(format!(
                "unknown session recipient {session:?}"
            ))),
        },
    }
}
