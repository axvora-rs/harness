use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use jiff::Timestamp;

use crate::error::Result;
use crate::model::{LessonsFile, SCHEMA};

use super::Harness;
use super::EngineSnapshot;
use super::Snapshot;
use super::is_expired;
use super::time::now_rfc3339;

impl Harness {
    /// Ensure the session record exists and is current. Returns the session id.
    pub fn ensure_session(&self, agent: Option<&str>) -> Result<String> {
        let agent = agent
            .map(str::to_owned)
            .or_else(|| self.current_agent.borrow().clone())
            .unwrap_or_else(|| "default".to_owned());
        self.current_agent.replace(Some(agent.clone()));
        self.mutate_full(|snapshot| {
            let now = now_rfc3339();
            if snapshot.state.sessions.is_empty()
                && let Some(legacy) = snapshot.state.session.clone()
            {
                let legacy_agent = legacy.agent.clone().unwrap_or_else(|| "default".to_owned());
                if let Some(active) = snapshot.state.active_task.clone() {
                    snapshot
                        .state
                        .active_tasks
                        .insert(legacy.id.clone(), active);
                }
                let completed = snapshot.state.tasks_completed_this_session;
                snapshot
                    .state
                    .completed_by_session
                    .insert(legacy.id.clone(), completed);
                snapshot.state.sessions.insert(legacy_agent, legacy);
            }
            if let Some(session) = snapshot.state.sessions.get_mut(&agent) {
                session.last_seen = now;
                return Ok(session.id.clone());
            }
            let base_id = format!(
                "S-{}",
                Timestamp::now()
                    .to_string()
                    .chars()
                    .filter(char::is_ascii_alphanumeric)
                    .collect::<String>()
            );
            let mut id = base_id.clone();
            let mut suffix = 2_u32;
            while snapshot
                .state
                .sessions
                .values()
                .any(|existing| existing.id == id)
                || snapshot.state.completed_by_session.contains_key(&id)
            {
                id = format!("{base_id}-{suffix}");
                suffix = suffix.saturating_add(1);
            }
            let session = crate::model::SessionInfo {
                id: id.clone(),
                agent: Some(agent.clone()),
                started_at: now.clone(),
                last_seen: now,
            };
            snapshot.state.sessions.insert(agent, session.clone());
            snapshot.state.session = Some(session);
            snapshot.state.completed_by_session.insert(id.clone(), 0);
            if snapshot.state.sessions.len() == 1 {
                snapshot.state.tasks_completed_this_session = 0;
            }
            Ok(id)
        })
    }

    /// Session id for this harness process, creating or refreshing it as needed.
    pub fn current_session_id(&self) -> Result<String> {
        self.ensure_session(None)
    }

    /// Agent identity carried by this handle, if one was selected.
    pub fn agent_name(&self) -> Option<String> {
        self.current_agent.borrow().clone()
    }

    /// Adopt an agent identity on a freshly opened handle without touching
    /// project state. Used by long-lived adapters that reopen the store per
    /// request and must keep the caller's session identity.
    pub fn set_agent(&self, agent: Option<&str>) {
        self.current_agent.replace(agent.map(str::to_owned));
    }

    /// Current session id and agent name without creating, refreshing, or
    /// writing a session. Read-only callers (context assembly, status) must
    /// prefer this over [`Harness::ensure_session`].
    pub fn current_identity(&self) -> Result<Option<(String, String)>> {
        let agent = self
            .current_agent
            .borrow()
            .clone()
            .unwrap_or_else(|| "default".to_owned());
        let snapshot = self.snapshot_full()?;
        Ok(snapshot
            .state
            .sessions
            .get(&agent)
            .map(|info| (info.id.clone(), agent)))
    }

    /// Active task owned by this process's session, if any.
    pub fn current_active_task(&self, snapshot: &EngineSnapshot) -> Option<String> {
        let agent = self
            .current_agent
            .borrow()
            .clone()
            .unwrap_or_else(|| "default".to_owned());
        let session = snapshot.state.sessions.get(&agent)?;
        snapshot.state.active_tasks.get(&session.id).cloned()
    }

    /// Record the last executed harness command.
    pub fn record_command(&self, command: &str) -> Result<()> {
        self.mutate_full(|snapshot| {
            snapshot.state.last_command = Some(command.to_owned());
            Ok(())
        })
    }

    /// Expire an active lease belonging to an earlier, interrupted session.
    pub fn recover_expired_lease(&self) -> Result<Option<String>> {
        self.mutate_full(|snapshot| {
            let mut first_recovered = None;
            let expired_ids: Vec<String> = snapshot
                .tasks
                .tasks
                .iter()
                .filter(|task| {
                    task.lease.as_ref().is_some_and(|lease| {
                        !snapshot
                            .state
                            .sessions
                            .values()
                            .any(|s| s.id == lease.session)
                            || is_expired(&lease.expires_at)
                    })
                })
                .map(|task| task.id.clone())
                .collect();
            for id in expired_ids {
                let Some(task) = snapshot.tasks.by_id_mut(&id) else {
                    continue;
                };
                if task.status == crate::model::TaskStatus::InProgress {
                    if task.attempts >= task.max_attempts {
                        task.status = crate::model::TaskStatus::Failed;
                    } else {
                        task.status = crate::model::TaskStatus::Ready;
                        // The interrupted attempt may have produced
                        // unknown side effects: never auto-retry it.
                        task.execution_uncertain = true;
                    }
                    task.notes.push(format!(
                        "recovered after interrupted session at {}",
                        now_rfc3339()
                    ));
                    task.updated_at = now_rfc3339();
                }
                let lease_session = task.lease.as_ref().map(|lease| lease.session.clone());
                task.lease = None;
                task.owner = None;
                if let Some(session) = lease_session
                    && snapshot
                        .state
                        .active_tasks
                        .get(&session)
                        .is_some_and(|task_id| *task_id == id)
                {
                    snapshot.state.active_tasks.remove(&session);
                }
                first_recovered.get_or_insert(id);
            }
            snapshot.state.active_task = snapshot.state.active_tasks.values().next().cloned();
            Ok(first_recovered)
        })
    }

    /// Persist a handoff document from the current snapshot.
    pub fn write_handoff(&self, notes: &[String]) -> Result<PathBuf> {
        let session_id = self.current_session_id()?;
        let agent = self
            .current_agent
            .borrow()
            .clone()
            .unwrap_or_else(|| "default".to_owned());
        let text = crate::handoff::render(self, notes)?;
        self.write_text("handoff.md", &text)?;
        self.mutate_full(|snapshot| {
            snapshot.state.last_command = Some("handoff".to_owned());
            snapshot
                .state
                .collaboration
                .release_session(&session_id, &crate::store::now_rfc3339());
            snapshot.state.sessions.remove(&agent);
            snapshot.state.active_tasks.remove(&session_id);
            if snapshot
                .state
                .session
                .as_ref()
                .is_some_and(|session| session.id == session_id)
            {
                snapshot.state.session = None;
            }
            snapshot.state.active_task = snapshot.state.active_tasks.values().next().cloned();
            Ok(())
        })?;
        Ok(self.harness_dir().join("handoff.md"))
    }

    /// Read-modify-write the lessons registry under the harness lock.
    pub fn update_lessons<R>(
        &self,
        change: impl FnOnce(&mut LessonsFile) -> Result<R>,
    ) -> Result<R> {
        self.with_lock(|| {
            let path = self.harness_dir().join("lessons.json");
            let mut lessons: LessonsFile = match fs::read_to_string(&path) {
                Ok(text) => serde_json::from_str(&text)?,
                Err(error) if error.kind() == ErrorKind::NotFound => LessonsFile {
                    schema: SCHEMA,
                    lessons: Vec::new(),
                },
                Err(error) => return Err(error.into()),
            };
            let result = change(&mut lessons)?;
            self.write_json("lessons.json", &lessons)?;
            Ok(result)
        })
    }
}
