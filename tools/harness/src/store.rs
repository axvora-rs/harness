//! Persistent harness storage: paths, locking, atomic writes, recovery.

use std::cell::RefCell;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread::sleep;
use std::time::{Duration, Instant};

use jiff::Timestamp;
use serde::Serialize;
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};

use crate::error::{HarnessError, Result};
use crate::model::{
    BlockersFile, GatesFile, HarnessConfig, LessonsFile, RequirementsFile, SCHEMA, SkillLock,
    StateFile, TasksFile,
};

/// Lowercase hex SHA-256 digest.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

/// Current UTC timestamp in RFC 3339 format.
pub fn now_rfc3339() -> String {
    Timestamp::now().round(jiff::Unit::Second).map_or_else(
        |_| Timestamp::now().to_string(),
        |timestamp| timestamp.to_string(),
    )
}

/// Parse an RFC 3339 timestamp.
pub fn parse_timestamp(value: &str) -> Option<Timestamp> {
    value.parse().ok()
}

/// Compact UTC timestamp suitable for identifiers and file names.
pub fn compact_now() -> String {
    now_rfc3339()
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .collect()
}

/// RFC 3339 timestamp `seconds` in the future.
pub fn plus_seconds(seconds: u64) -> String {
    Timestamp::now()
        .checked_add(jiff::Span::new().seconds(seconds.min(i64::MAX as u64) as i64))
        .map_or_else(|_| now_rfc3339(), |timestamp| timestamp.to_string())
}

fn is_expired(value: &str) -> bool {
    parse_timestamp(value).is_some_and(|timestamp| timestamp <= Timestamp::now())
}

/// Handle to one AXVORA repository root.
pub struct Harness {
    pub root: PathBuf,
    pub config: HarnessConfig,
    warnings: RefCell<Vec<String>>,
    current_agent: RefCell<Option<String>>,
}

impl Harness {
    /// Absolute path of the project root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Open an initialized harness.
    pub fn open(root: &Path) -> Result<Self> {
        let root = root.to_path_buf();
        let config_path = root.join(".harness").join("config.toml");
        if !config_path.is_file() {
            return Err(HarnessError::Config(format!(
                "{} is missing; run `cargo run -p axvora-harness -- init`",
                config_path.display()
            )));
        }
        let text = fs::read_to_string(&config_path)?;
        let config: HarnessConfig = toml::from_str(&text)?;
        Ok(Self {
            root,
            config,
            warnings: RefCell::new(Vec::new()),
            current_agent: RefCell::new(None),
        })
    }

    /// Directory containing every harness document.
    pub fn harness_dir(&self) -> PathBuf {
        self.root.join(".harness")
    }

    /// Directory containing immutable evidence records.
    pub fn evidence_dir(&self) -> PathBuf {
        self.harness_dir().join("evidence")
    }

    /// Directory containing evaluation reports.
    pub fn evaluations_dir(&self) -> PathBuf {
        self.harness_dir().join("evaluations")
    }

    /// Take accumulated recovery warnings.
    pub fn take_warnings(&self) -> Vec<String> {
        std::mem::take(&mut self.warnings.borrow_mut())
    }

    fn warn(&self, message: String) {
        self.warnings.borrow_mut().push(message);
    }

    // -- loading ---------------------------------------------------------

    fn read_toml<T: DeserializeOwned>(&self, name: &str) -> Result<T> {
        let path = self.harness_dir().join(name);
        let text = fs::read_to_string(&path).map_err(|error| {
            HarnessError::Config(format!("cannot read {}: {error}", path.display()))
        })?;
        toml::from_str(&text).map_err(|error| {
            HarnessError::Config(format!("cannot parse {}: {error}", path.display()))
        })
    }

    fn read_json<T: DeserializeOwned>(&self, name: &str) -> Result<T> {
        let path = self.harness_dir().join(name);
        match parse_json_file(&path) {
            Ok(value) => Ok(value),
            Err(primary) => {
                let backup = backup_path(&path);
                match parse_json_file(&backup) {
                    Ok(value) => {
                        fs::copy(&backup, &path)?;
                        self.warn(format!(
                            "{name} was corrupted ({primary}); restored from {}",
                            backup.display()
                        ));
                        Ok(value)
                    }
                    Err(_) => Err(HarnessError::State(format!(
                        "{name} is corrupted and no valid backup exists: {primary}"
                    ))),
                }
            }
        }
    }

    /// Load the requirements registry.
    pub fn requirements(&self) -> Result<RequirementsFile> {
        self.read_toml("requirements.toml")
    }

    /// Load the quality gate definitions.
    pub fn gates(&self) -> Result<GatesFile> {
        self.read_toml("quality-gates.toml")
    }

    /// Load the reviewed skill inventory.
    pub fn skills(&self) -> Result<SkillLock> {
        self.read_json("skill-lock.json")
    }

    /// Load the lessons registry.
    pub fn lessons(&self) -> Result<LessonsFile> {
        self.read_json("lessons.json")
    }

    /// Load tasks, state, and blockers as one consistent snapshot.
    pub fn snapshot(&self) -> Result<Snapshot> {
        self.with_lock(|| {
            self.recover_snapshot_journal()?;
            self.snapshot_unlocked()
        })
    }

    fn snapshot_unlocked(&self) -> Result<Snapshot> {
        Ok(Snapshot {
            tasks: self.read_json("tasks.json")?,
            state: self.read_json("state.json")?,
            blockers: self.read_json("blockers.json")?,
        })
    }

    // -- mutation --------------------------------------------------------

    /// Acquire the harness lock, apply `change`, and atomically persist all
    /// mutable documents. Retries when another process or thread holds it.
    pub fn mutate<R>(&self, change: impl FnOnce(&mut Snapshot) -> Result<R>) -> Result<R> {
        self.with_lock(|| {
            self.recover_snapshot_journal()?;
            let mut snapshot = self.snapshot_unlocked()?;
            let result = change(&mut snapshot)?;
            snapshot.tasks.revision = snapshot.tasks.revision.saturating_add(1);
            snapshot.state.revision = snapshot.state.revision.saturating_add(1);
            snapshot.blockers.revision = snapshot.blockers.revision.saturating_add(1);
            snapshot.state.updated_at = now_rfc3339();
            self.commit_snapshot(&snapshot)?;
            Ok(result)
        })
    }

    fn commit_snapshot(&self, snapshot: &Snapshot) -> Result<()> {
        let files = [
            ("tasks.json", serde_json::to_vec_pretty(&snapshot.tasks)?),
            ("state.json", serde_json::to_vec_pretty(&snapshot.state)?),
            (
                "blockers.json",
                serde_json::to_vec_pretty(&snapshot.blockers)?,
            ),
        ]
        .into_iter()
        .map(|(name, bytes)| (name.to_owned(), bytes))
        .collect();
        let journal = SnapshotJournal { files };
        write_atomic(
            &self.harness_dir().join("snapshot-journal.json"),
            &serde_json::to_vec(&journal)?,
        )?;
        self.recover_snapshot_journal()
    }

    fn recover_snapshot_journal(&self) -> Result<()> {
        let path = self.harness_dir().join("snapshot-journal.json");
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        let journal: SnapshotJournal = serde_json::from_slice(&bytes).map_err(|error| {
            HarnessError::State(format!("snapshot transaction journal is invalid: {error}"))
        })?;
        for (name, contents) in journal.files {
            if !matches!(name.as_str(), "tasks.json" | "state.json" | "blockers.json") {
                return Err(HarnessError::State(format!(
                    "snapshot journal contains unexpected file {name}"
                )));
            }
            write_atomic(&self.harness_dir().join(name), &contents)?;
        }
        fs::remove_file(path)?;
        Ok(())
    }

    fn with_lock<R>(&self, action: impl FnOnce() -> Result<R>) -> Result<R> {
        let lock_path = self.harness_dir().join(".lock");
        let timeout = Duration::from_millis(self.config.execution.lock_timeout_ms);
        let stale_after = Duration::from_secs(self.config.execution.stale_lock_secs);
        let deadline = Instant::now() + timeout;
        loop {
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&lock_path)
            {
                Ok(mut file) => {
                    let _ = writeln!(
                        file,
                        "pid={} at={} host={}",
                        std::process::id(),
                        now_rfc3339(),
                        hostname()
                    );
                    break;
                }
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                    if lock_is_stale(&lock_path, stale_after) {
                        let _ = fs::remove_file(&lock_path);
                        continue;
                    }
                    if Instant::now() >= deadline {
                        return Err(HarnessError::LockTimeout(
                            self.config.execution.lock_timeout_ms,
                        ));
                    }
                    sleep(Duration::from_millis(25));
                }
                Err(error) => return Err(error.into()),
            }
        }
        let result = action();
        let _ = fs::remove_file(&lock_path);
        result
    }

    /// Write JSON atomically, keeping the previous version as `.bak`.
    pub fn write_json<T: Serialize>(&self, name: &str, value: &T) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(value)?;
        write_atomic(&self.harness_dir().join(name), &bytes)
    }

    /// Write TOML atomically.
    pub fn write_toml<T: Serialize>(&self, name: &str, value: &T) -> Result<()> {
        let text = toml::to_string_pretty(value)?;
        write_atomic(&self.harness_dir().join(name), text.as_bytes())
    }

    /// Write markdown or plain text atomically.
    pub fn write_text(&self, name: &str, text: &str) -> Result<()> {
        write_atomic(&self.harness_dir().join(name), text.as_bytes())
    }

    /// Current Git revision, when the project is a Git work tree with commits.
    pub fn git_revision(&self) -> Option<String> {
        let output = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(["rev-parse", "HEAD"])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let revision = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if revision.is_empty() {
            None
        } else {
            Some(revision)
        }
    }

    /// Ensure the session record exists and is current. Returns the session id.
    pub fn ensure_session(&self, agent: Option<&str>) -> Result<String> {
        let agent = agent
            .map(str::to_owned)
            .or_else(|| self.current_agent.borrow().clone())
            .unwrap_or_else(|| "default".to_owned());
        self.current_agent.replace(Some(agent.clone()));
        self.mutate(|snapshot| {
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
                snapshot.state.completed_by_session.insert(
                    legacy.id.clone(),
                    snapshot.state.tasks_completed_this_session,
                );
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

    /// Active task owned by this process's session, if any.
    pub fn current_active_task(&self, snapshot: &Snapshot) -> Option<String> {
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
        self.mutate(|snapshot| {
            snapshot.state.last_command = Some(command.to_owned());
            Ok(())
        })
    }

    /// Expire an active lease belonging to an earlier, interrupted session.
    pub fn recover_expired_lease(&self) -> Result<Option<String>> {
        self.mutate(|snapshot| {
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
                    }
                    task.notes.push(format!(
                        "recovered after interrupted session at {}",
                        now_rfc3339()
                    ));
                    task.updated_at = now_rfc3339();
                }
                task.lease = None;
                task.owner = None;
                let lease_session = task.lease.as_ref().map(|lease| lease.session.clone());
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
        self.mutate(|snapshot| {
            snapshot.state.last_command = Some("handoff".to_owned());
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

/// Consistent snapshot of every mutable document.
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub tasks: TasksFile,
    pub state: StateFile,
    pub blockers: BlockersFile,
}

#[derive(serde::Deserialize, serde::Serialize)]
struct SnapshotJournal {
    files: std::collections::BTreeMap<String, Vec<u8>>,
}

impl Snapshot {
    /// Open blockers.
    pub fn open_blockers(&self) -> impl Iterator<Item = &crate::model::Blocker> {
        self.blockers.open()
    }
}

fn backup_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    path.with_file_name(format!("{name}.bak"))
}

fn parse_json_file<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let text = fs::read_to_string(path)?;
    serde_json::from_str(&text).map_err(HarnessError::from)
}

fn lock_is_stale(path: &Path, stale_after: Duration) -> bool {
    let age = fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| modified.elapsed().ok())
        .is_some_and(|age| age > stale_after);
    if !age {
        return false;
    }
    let contents = fs::read_to_string(path).unwrap_or_default();
    let owner_host = contents
        .split_whitespace()
        .find_map(|part| part.strip_prefix("host="));
    let owner_pid = contents
        .split_whitespace()
        .find_map(|part| part.strip_prefix("pid="))
        .and_then(|value| value.parse::<u32>().ok());
    match (owner_host, owner_pid) {
        (Some(host), Some(pid)) if host == hostname() => !process_is_alive(pid),
        _ => true,
    }
}

fn hostname() -> String {
    Command::new("hostname")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "unknown-host".to_owned())
}

fn process_is_alive(pid: u32) -> bool {
    Command::new("/bin/kill")
        .args(["-0", &pid.to_string()])
        .status()
        .is_ok_and(|status| status.success())
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| HarnessError::State(format!("{} has no parent", path.display())))?;
    fs::create_dir_all(parent)?;
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "harness".to_owned());
    let temporary = parent.join(format!(".{file_name}.tmp.{}", std::process::id()));
    {
        let mut file = File::create(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    if path.exists() {
        fs::copy(path, backup_path(path))?;
    }
    fs::rename(&temporary, path)?;
    Ok(())
}

/// Files created by `init`.
pub struct InitReport {
    pub created: Vec<String>,
    pub existing: Vec<String>,
}

/// Scaffold a harness directory without overwriting existing documents.
pub fn init(root: &Path) -> Result<InitReport> {
    let harness_dir = root.join(".harness");
    fs::create_dir_all(harness_dir.join("evidence"))?;
    fs::create_dir_all(harness_dir.join("evaluations"))?;

    let config = HarnessConfig::default();
    let now = now_rfc3339();
    let tasks = TasksFile {
        schema: SCHEMA,
        revision: 0,
        tasks: Vec::new(),
    };
    let state = StateFile {
        schema: SCHEMA,
        revision: 0,
        registry_hash: String::new(),
        registry_ids: Vec::new(),
        registry_entries: std::collections::BTreeMap::new(),
        session: None,
        sessions: std::collections::BTreeMap::new(),
        active_task: None,
        active_tasks: std::collections::BTreeMap::new(),
        tasks_completed_this_session: 0,
        completed_by_session: std::collections::BTreeMap::new(),
        last_command: None,
        updated_at: now.clone(),
    };
    let blockers = BlockersFile {
        schema: SCHEMA,
        revision: 0,
        blockers: Vec::new(),
    };
    let lessons = LessonsFile {
        schema: SCHEMA,
        lessons: Vec::new(),
    };

    let mut report = InitReport {
        created: Vec::new(),
        existing: Vec::new(),
    };

    let config_text = toml::to_string_pretty(&config)?;
    create_if_missing(
        &harness_dir.join("config.toml"),
        config_text.as_bytes(),
        &mut report,
    )?;
    create_if_missing(
        &harness_dir.join("tasks.json"),
        serde_json::to_string_pretty(&tasks)?.as_bytes(),
        &mut report,
    )?;
    create_if_missing(
        &harness_dir.join("state.json"),
        serde_json::to_string_pretty(&state)?.as_bytes(),
        &mut report,
    )?;
    create_if_missing(
        &harness_dir.join("blockers.json"),
        serde_json::to_string_pretty(&blockers)?.as_bytes(),
        &mut report,
    )?;
    create_if_missing(
        &harness_dir.join("lessons.json"),
        serde_json::to_string_pretty(&lessons)?.as_bytes(),
        &mut report,
    )?;
    create_if_missing(
        &harness_dir.join("handoff.md"),
        b"# Session handoff\n\nNo session has recorded a handoff yet. Run `just harness-handoff`.\n",
        &mut report,
    )?;

    for name in ["requirements.toml", "quality-gates.toml"] {
        let path = harness_dir.join(name);
        if path.exists() {
            report.existing.push(name.to_owned());
        } else {
            let schema = format!("schema = {SCHEMA}\n");
            fs::write(&path, schema)?;
            report.created.push(name.to_owned());
        }
    }

    let skill_path = harness_dir.join("skill-lock.json");
    if skill_path.exists() {
        report.existing.push("skill-lock.json".to_owned());
    } else {
        let skills = SkillLock {
            schema: SCHEMA,
            skills: Vec::new(),
            routes: Vec::new(),
        };
        fs::write(&skill_path, serde_json::to_vec_pretty(&skills)?)?;
        report.created.push("skill-lock.json".to_owned());
    }

    Ok(report)
}

fn create_if_missing(path: &Path, bytes: &[u8], report: &mut InitReport) -> Result<()> {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    if path.exists() {
        report.existing.push(name);
    } else {
        fs::write(path, bytes)?;
        report.created.push(name);
    }
    Ok(())
}
