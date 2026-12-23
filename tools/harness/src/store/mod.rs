//! Persistent harness storage: paths, locking, atomic writes, recovery.

use std::cell::RefCell;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread::sleep;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::error::{HarnessError, Result};
use crate::model::{
    BlockersFile, GatesFile, HarnessConfig, HarnessConfigFile, LessonsFile, RequirementsFile,
    SkillLock, StateDocument, StateFile, TasksFile,
};

/// Lowercase hex SHA-256 digest.
mod init;
mod io;
mod session;
mod time;

pub use init::{InitReport, init};
// EngineSnapshot is defined below and used crate-wide.
use io::hostname;
pub(crate) use io::lock_is_stale;
pub(crate) use io::{backup_path, parse_json_file, write_atomic, write_replace};
use time::is_expired;
pub use time::{compact_now, now_rfc3339, parse_timestamp, plus_seconds, sha256_hex};

/// Handle to one AXVORA repository root.
pub struct Harness {
    pub root: PathBuf,
    pub config: HarnessConfig,
    /// Full on-disk configuration including additive 0.2.1 sections.
    pub(crate) config_file: HarnessConfigFile,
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
        let config_file: HarnessConfigFile = toml::from_str(&text)?;
        let config = config_file.to_public();
        Ok(Self {
            root,
            config,
            config_file,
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
                        // Atomic restore: a crash mid-copy must not tear
                        // the primary file (backup stays valid meanwhile).
                        write_atomic(&path, &fs::read(&backup)?)?;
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

    /// Persist the requirements registry atomically.
    pub fn save_requirements(&self, requirements: &RequirementsFile) -> Result<()> {
        let text = toml::to_string_pretty(requirements)?;
        write_atomic(
            &self.harness_dir().join("requirements.toml"),
            text.as_bytes(),
        )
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
        Ok(self.snapshot_full()?.to_public())
    }

    /// Full snapshot including additive state sections.
    pub(crate) fn snapshot_full(&self) -> Result<EngineSnapshot> {
        self.with_lock(|| {
            self.recover_snapshot_journal()?;
            self.snapshot_unlocked()
        })
    }

    fn snapshot_unlocked(&self) -> Result<EngineSnapshot> {
        Ok(EngineSnapshot {
            tasks: self.read_json("tasks.json")?,
            state: self.read_json("state.json")?,
            blockers: self.read_json("blockers.json")?,
        })
    }

    /// Run `action` while holding the harness filesystem lock. Used by
    /// subsystems that persist their own documents (for example learning).
    /// The action must not call another locking harness method.
    pub fn with_exclusive_lock<R>(&self, action: impl FnOnce() -> Result<R>) -> Result<R> {
        self.with_lock(action)
    }

    // -- mutation --------------------------------------------------------

    /// Acquire the harness lock, apply `change`, and atomically persist all
    /// mutable documents. Retries when another process or thread holds it.
    pub fn mutate<R>(&self, change: impl FnOnce(&mut Snapshot) -> Result<R>) -> Result<R> {
        self.mutate_full(|engine| {
            let mut public = engine.to_public();
            let result = change(&mut public)?;
            engine.tasks = public.tasks;
            engine.state.core = public.state;
            engine.blockers = public.blockers;
            Ok(result)
        })
    }

    /// Mutate the full snapshot including additive state sections.
    pub(crate) fn mutate_full<R>(
        &self,
        change: impl FnOnce(&mut EngineSnapshot) -> Result<R>,
    ) -> Result<R> {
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

    fn commit_snapshot(&self, snapshot: &EngineSnapshot) -> Result<()> {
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
        // Ownership token: release must only remove *our* lock file. If
        // our lock went stale and another owner replaced it, deleting it
        // would silently break their exclusion.
        let token = format!(
            "pid={} at={} host={}",
            std::process::id(),
            now_rfc3339(),
            hostname()
        );
        loop {
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&lock_path)
            {
                Ok(mut file) => {
                    let _ = writeln!(file, "{token}");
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
        match fs::read_to_string(&lock_path) {
            Ok(contents) if contents.trim() == token => {
                let _ = fs::remove_file(&lock_path);
            }
            // Foreign owner replaced the lock (stale steal): leave it.
            _ => {}
        }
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
}

/// Consistent snapshot of every mutable document.
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub tasks: TasksFile,
    pub state: StateFile,
    pub blockers: BlockersFile,
}

/// Full mutable snapshot including additive state sections.
#[derive(Clone, Debug)]
pub struct EngineSnapshot {
    pub tasks: TasksFile,
    pub state: StateDocument,
    pub blockers: BlockersFile,
}

impl EngineSnapshot {
    pub fn to_public(&self) -> Snapshot {
        Snapshot {
            tasks: self.tasks.clone(),
            state: self.state.to_public(),
            blockers: self.blockers.clone(),
        }
    }

    pub fn open_blockers(&self) -> impl Iterator<Item = &crate::model::Blocker> {
        self.blockers.open()
    }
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
