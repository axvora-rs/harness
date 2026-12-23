//! Ecosystem-wide collaboration across independent repository checkouts.
//!
//! The repository-local fabric stays authoritative for tasks and evidence.
//! This layer adds only shared coordination state under
//! `<ecosystem-root>/.axvora/coordination/`, discovered from an explicit
//! `axvora-ecosystem.toml` marker. No daemon, database, broker, or new
//! dependency is introduced: one lock, one atomically written JSON document,
//! and the existing Aerial-derived mailbox replay.
//!
//! Trust model: the marker and root are local filesystem state. Repository
//! names are resolved and canonicalized under the root; a session may only act
//! for the repository it registered from (or take ecosystem-wide claims when
//! explicitly registered for them).

mod board;
mod claim;
mod config;
mod graph;
mod mail;
mod mcp;
mod recipient;
mod session;
mod state;

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

pub use claim::ClaimRequest;
pub use config::{EcoConfig, EcosystemMarker};
pub use mcp::{call as mcp_call, tools as mcp_tools};
pub use session::{RecoveryReport, SessionView};
pub use state::{
    BoardKind, ClaimKind, EcoBoardEntry, EcoClaim, EcoSession, EcosystemState, Liveness,
    SessionStatus,
};

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use jiff::Timestamp;
use serde::Serialize;

use crate::error::{HarnessError, Result};
use crate::store::{now_rfc3339, parse_json_file, write_atomic};

/// Marker file that makes an ecosystem root explicit and trusted.
pub const MARKER: &str = "axvora-ecosystem.toml";
/// Lock wait before reporting contention.
const LOCK_TIMEOUT_MS: u64 = 5_000;
/// A lock older than this is assumed abandoned; mutations are short.
const LOCK_STALE_SECS: u64 = 30;
/// Default cap for one claim TTL.
pub const MAX_CLAIM_TTL_SECS: u64 = 86_400;

static LOCK_RETRIES: AtomicU64 = AtomicU64::new(0);

/// Number of lock retries observed in this process (contention metric).
pub fn lock_retries() -> u64 {
    LOCK_RETRIES.load(Ordering::Relaxed)
}

/// One discovered ecosystem root.
#[derive(Clone, Debug)]
pub struct Ecosystem {
    root: PathBuf,
    marker: EcosystemMarker,
}

impl Ecosystem {
    /// Discover the nearest ancestor containing the marker.
    ///
    /// `AXVORA_ECOSYSTEM_ROOT` is honored only when that directory actually
    /// contains a regular marker file; the environment variable can never
    /// point at an unrelated directory.
    pub fn discover(start: &Path) -> Result<Self> {
        let explicit = std::env::var_os("AXVORA_ECOSYSTEM_ROOT").map(PathBuf::from);
        Self::discover_from(start, explicit.as_deref())
    }

    /// Testable discovery: `explicit` replaces the environment override.
    pub fn discover_from(start: &Path, explicit: Option<&Path>) -> Result<Self> {
        let start = start.canonicalize()?;
        if let Some(explicit) = explicit {
            let root = explicit.canonicalize()?;
            return Self::open_root(&root);
        }
        let mut current = if start.is_dir() {
            Some(start.as_path())
        } else {
            start.parent()
        };
        while let Some(directory) = current {
            if directory.join(MARKER).is_file() {
                return Self::open_root(directory);
            }
            current = directory.parent();
        }
        Err(HarnessError::Config(format!(
            "no {MARKER} found from {}; initialize one with `axvora-harness eco init <root>`",
            start.display()
        )))
    }

    /// Open an explicit root, requiring a regular (non-symlink) marker.
    pub fn open_root(root: &Path) -> Result<Self> {
        let root = root.canonicalize()?;
        let marker_path = root.join(MARKER);
        let metadata = fs::symlink_metadata(&marker_path).map_err(|error| {
            HarnessError::Config(format!(
                "{} is not readable: {error}",
                marker_path.display()
            ))
        })?;
        if !metadata.file_type().is_file() {
            return Err(HarnessError::Config(format!(
                "{} must be a regular file, not a symlink",
                marker_path.display()
            )));
        }
        let marker: EcosystemMarker = toml::from_str(&fs::read_to_string(&marker_path)?)?;
        safe_name(&marker.id)?;
        marker.coordination.validate()?;
        Ok(Self { root, marker })
    }

    /// Canonical ecosystem root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Shared ecosystem identity.
    pub fn id(&self) -> &str {
        &self.marker.id
    }

    /// Coordination policy.
    pub fn config(&self) -> &EcoConfig {
        &self.marker.coordination
    }

    /// Shared coordination directory (never a repository's `.harness`).
    pub fn coordination_dir(&self) -> PathBuf {
        self.root.join(".axvora").join("coordination")
    }

    /// Shared state document.
    pub fn state_path(&self) -> PathBuf {
        self.coordination_dir().join("state.json")
    }

    fn lock_path(&self) -> PathBuf {
        self.coordination_dir().join("lock")
    }

    /// Resolve a repository name under the trusted root.
    pub fn repo_path(&self, repo: &str) -> Result<PathBuf> {
        let component = safe_name(repo)?;
        let canonical = self.root.join(component).canonicalize().map_err(|_| {
            HarnessError::Usage(format!(
                "repository '{repo}' does not exist under {}",
                self.root.display()
            ))
        })?;
        if !canonical.starts_with(&self.root) {
            return Err(HarnessError::Refused(format!(
                "repository '{repo}' resolves outside the ecosystem root"
            )));
        }
        Ok(canonical)
    }

    /// Resolve a repository and enforce the optional allowlist.
    pub fn authorize_repo(&self, repo: &str) -> Result<()> {
        self.repo_path(repo)?;
        if !self.marker.coordination.repos.is_empty()
            && !self
                .marker
                .coordination
                .repos
                .iter()
                .any(|known| known == repo)
        {
            return Err(HarnessError::Refused(format!(
                "repository '{repo}' is not authorized by the ecosystem allowlist"
            )));
        }
        Ok(())
    }

    /// Read the shared state; a missing document is the empty state.
    pub fn load_state(&self) -> Result<EcosystemState> {
        match parse_json_file(&self.state_path()) {
            Ok(state) => Ok(state),
            Err(HarnessError::Io(error)) if error.kind() == ErrorKind::NotFound => {
                Ok(EcosystemState::default())
            }
            Err(error) => Err(error),
        }
    }

    /// Atomically persist the shared state through the harness writer.
    pub fn save_state(&self, state: &EcosystemState) -> Result<()> {
        write_atomic(&self.state_path(), &serde_json::to_vec_pretty(state)?)
    }

    /// Locked read-modify-write transaction over the shared state.
    pub fn mutate<R>(&self, change: impl FnOnce(&mut EcosystemState) -> Result<R>) -> Result<R> {
        self.with_lock(|| {
            let mut state = self.load_state()?;
            let result = change(&mut state)?;
            state.revision = state.revision.saturating_add(1);
            state.updated_at = now_rfc3339();
            self.save_state(&state)?;
            Ok(result)
        })
    }

    fn with_lock<R>(&self, action: impl FnOnce() -> Result<R>) -> Result<R> {
        let path = self.lock_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let token = format!("pid={} at={}", std::process::id(), now_rfc3339());
        let deadline = Instant::now() + Duration::from_millis(LOCK_TIMEOUT_MS);
        loop {
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut file) => {
                    let _ = writeln!(file, "{token}");
                    break;
                }
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                    if lock_is_stale(&path, Duration::from_secs(LOCK_STALE_SECS)) {
                        let _ = fs::remove_file(&path);
                        continue;
                    }
                    if Instant::now() >= deadline {
                        return Err(HarnessError::LockTimeout(LOCK_TIMEOUT_MS));
                    }
                    LOCK_RETRIES.fetch_add(1, Ordering::Relaxed);
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => return Err(error.into()),
            }
        }
        let result = action();
        // Only remove the lock we still own.
        match fs::read_to_string(&path) {
            Ok(contents) if contents.trim() == token => {
                let _ = fs::remove_file(&path);
            }
            _ => {}
        }
        result
    }
}

/// Compact, honest metrics for storage and context cost.
#[derive(Clone, Debug, Serialize)]
pub struct EcoMetrics {
    pub ecosystem: String,
    pub root: String,
    pub state_bytes: u64,
    pub sessions: usize,
    pub live_sessions: usize,
    pub active_claims: usize,
    pub mailbox_records: usize,
    pub board_entries: usize,
    pub lock_retries: u64,
    pub context_chars: usize,
    /// Estimate from the harness token estimator, not measured model usage.
    pub estimated_context_tokens: usize,
}

impl Ecosystem {
    /// Snapshot the coordination size and context cost.
    pub fn metrics(&self) -> Result<EcoMetrics> {
        let state = self.load_state()?;
        let now = Timestamp::now();
        let now_text = now_rfc3339();
        let live_sessions = state
            .sessions
            .values()
            .filter(|session| session::liveness(session, now, self.config()) == Liveness::Live)
            .count();
        let active_claims = state
            .claims
            .iter()
            .filter(|claim| claim.is_active(&now_text))
            .count();
        let context = format!(
            "ecosystem {} rev {}: {} sessions ({} live), {} active claims, {} mailbox records, {} board entries",
            self.marker.id,
            state.revision,
            state.sessions.len(),
            live_sessions,
            active_claims,
            state.coordination.records.len(),
            state.board.len()
        );
        Ok(EcoMetrics {
            ecosystem: self.marker.id.clone(),
            root: self.root.display().to_string(),
            state_bytes: fs::metadata(self.state_path()).map_or(0, |meta| meta.len()),
            sessions: state.sessions.len(),
            live_sessions,
            active_claims,
            mailbox_records: state.coordination.records.len(),
            board_entries: state.board.len(),
            lock_retries: lock_retries(),
            context_chars: context.chars().count(),
            estimated_context_tokens: crate::token::estimate_tokens(&context),
        })
    }
}

/// Restrict a name to one safe path component.
fn safe_name(value: &str) -> Result<&str> {
    let valid = !value.is_empty()
        && value.len() <= 128
        && value != "."
        && value != ".."
        && value.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
        });
    if valid {
        Ok(value)
    } else {
        Err(HarnessError::Usage(format!(
            "invalid name '{value}': use at most 128 letters, digits, '.', '-' or '_'"
        )))
    }
}

fn lock_is_stale(path: &Path, ttl: Duration) -> bool {
    fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| modified.elapsed().ok())
        .is_some_and(|age| age > ttl)
}
