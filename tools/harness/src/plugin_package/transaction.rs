//! Installation transactions: an exclusive project lock plus a rollback
//! snapshot with hash-checked restoration.
//!
//! The snapshot is written *before* configuration is mutated, so a crash
//! leaves either the previous state or an incomplete snapshot that the next
//! install reuses. Rollback refuses to overwrite changes made after install.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::error::{HarnessError, Result};
use crate::store::sha256_hex;

use super::Client;
use super::paths;

mod validation;

/// Lock files older than this are considered abandoned after a crash.
pub const STALE_LOCK_SECS: u64 = 300;

/// Exclusive project-local installation lock, released on drop.
pub struct InstallLock {
    path: PathBuf,
}

impl InstallLock {
    /// Acquire with the default five-second budget.
    pub fn acquire(root: &Path) -> Result<Self> {
        Self::acquire_for(root, Duration::from_secs(5))
    }

    /// Acquire, reclaiming a stale lock, or fail after `timeout`.
    pub fn acquire_for(root: &Path, timeout: Duration) -> Result<Self> {
        let path = paths::install_lock(root);
        paths::ensure_no_symlink(root, &path)?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let deadline = Instant::now() + timeout;
        loop {
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(mut file) => {
                    let _ = writeln!(file, "{} {}", std::process::id(), now_unix());
                    return Ok(Self { path });
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    if is_stale(&path) {
                        let _ = fs::remove_file(&path);
                        continue;
                    }
                    if Instant::now() >= deadline {
                        return Err(HarnessError::Budget(format!(
                            "plugin installation lock is held: {}",
                            path.display()
                        )));
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(error) => return Err(error.into()),
            }
        }
    }
}

impl Drop for InstallLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn is_stale(path: &Path) -> bool {
    let recorded = fs::read_to_string(path).ok().and_then(|text| {
        text.split_whitespace()
            .nth(1)
            .and_then(|value| value.parse::<u64>().ok())
    });
    match recorded {
        Some(timestamp) => now_unix().saturating_sub(timestamp) > STALE_LOCK_SECS,
        None => fs::metadata(path)
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age > Duration::from_secs(STALE_LOCK_SECS)),
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct FileEntry {
    path: PathBuf,
    before: Option<String>,
    before_sha: Option<String>,
    after_sha: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Meta {
    client: String,
    version: String,
    config_path: PathBuf,
    before_config: Option<String>,
    before_config_sha: Option<String>,
    after_config_sha: Option<String>,
    files: Vec<FileEntry>,
}

/// A persisted rollback point for one client.
pub struct Snapshot {
    dir: PathBuf,
    meta: Meta,
}

/// What a rollback restored.
#[derive(Debug)]
pub struct RollbackReport {
    pub client: Client,
    pub config: PathBuf,
    pub restored_files: Vec<PathBuf>,
    pub removed_files: Vec<PathBuf>,
}

fn read_meta(dir: &Path) -> Result<Option<Meta>> {
    let path = dir.join("meta.json");
    match fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text).map(Some).map_err(|error| {
            HarnessError::Config(format!("{} is corrupt: {error}", path.display()))
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn write_meta(dir: &Path, meta: &Meta) -> Result<()> {
    fs::create_dir_all(dir)?;
    fs::write(dir.join("meta.json"), serde_json::to_string_pretty(meta)?)?;
    Ok(())
}

fn file_sha(path: &Path) -> Result<Option<String>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(sha256_hex(&bytes))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

impl Snapshot {
    /// Capture the current state before an install mutates it.
    pub fn capture(
        root: &Path,
        client: Client,
        config_path: &Path,
        managed: &[PathBuf],
    ) -> Result<Self> {
        let dir = paths::rollback_dir(root, &client.to_string());
        for path in [dir.as_path(), dir.join("meta.json").as_path(), config_path]
            .into_iter()
            .chain(managed.iter().map(PathBuf::as_path))
        {
            paths::ensure_no_symlink(root, path)?;
        }
        if let Some(meta) = read_meta(&dir)?
            && meta.after_config_sha.is_none()
        {
            validation::validate(root, client, &dir, &meta)?;
            if meta.config_path != config_path {
                return Err(HarnessError::Config(
                    "rollback configuration changed; inspect the snapshot".to_owned(),
                ));
            }
            // A previous install crashed mid-transaction: keep its original
            // rollback point instead of snapshotting the partial state.
            return Ok(Self { dir, meta });
        }
        let config_bytes = read_optional(config_path)?;
        let managed_bytes = managed
            .iter()
            .map(|path| read_optional(path))
            .collect::<Result<Vec<_>>>()?;
        match fs::remove_dir_all(&dir) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        let before = dir.join("before");
        fs::create_dir_all(&before)?;

        let before_config_sha = config_bytes.as_deref().map(sha256_hex);
        if let Some(bytes) = &config_bytes {
            fs::write(before.join("config"), bytes)?;
        }
        let mut files = Vec::new();
        for (index, (path, bytes)) in managed.iter().zip(managed_bytes).enumerate() {
            let name = format!("file-{index}");
            if let Some(bytes) = &bytes {
                fs::write(before.join(&name), bytes)?;
            }
            files.push(FileEntry {
                path: path.clone(),
                before: bytes.as_ref().map(|_| name),
                before_sha: bytes.as_deref().map(sha256_hex),
                after_sha: None,
            });
        }
        let meta = Meta {
            client: client.to_string(),
            version: super::PLUGIN_VERSION.to_owned(),
            config_path: config_path.to_path_buf(),
            before_config: config_bytes.as_ref().map(|_| "config".to_owned()),
            before_config_sha,
            after_config_sha: None,
            files,
        };
        write_meta(&dir, &meta)?;
        Ok(Self { dir, meta })
    }

    /// Record the post-install hashes that rollback will verify.
    pub fn commit(&mut self) -> Result<()> {
        self.meta.after_config_sha = file_sha(&self.meta.config_path)?;
        for entry in &mut self.meta.files {
            entry.after_sha = file_sha(&entry.path)?;
        }
        write_meta(&self.dir, &self.meta)
    }
}

/// Restore the last committed snapshot if nothing changed since install.
pub fn rollback(root: &Path, client: Client) -> Result<RollbackReport> {
    let dir = paths::rollback_dir(root, &client.to_string());
    paths::ensure_no_symlink(root, &dir.join("meta.json"))?;
    let meta = read_meta(&dir)?.ok_or_else(|| {
        HarnessError::Config(format!("no rollback snapshot for {client}; install first"))
    })?;
    validation::validate(root, client, &dir, &meta)?;
    let Some(expected_config) = &meta.after_config_sha else {
        return Err(HarnessError::Config(
            "rollback snapshot is incomplete (install may have crashed); rerun install first"
                .to_owned(),
        ));
    };
    let config_now = file_sha(&meta.config_path)?;
    if config_now.as_deref() != Some(expected_config.as_str()) {
        return Err(HarnessError::Config(format!(
            "{} changed since install; refusing to overwrite concurrent edits",
            meta.config_path.display()
        )));
    }
    for entry in &meta.files {
        if file_sha(&entry.path)?.as_deref() != entry.after_sha.as_deref() {
            return Err(HarnessError::Config(format!(
                "{} changed since install; refusing to overwrite concurrent edits",
                entry.path.display()
            )));
        }
    }

    let before = dir.join("before");
    restore(
        &meta.config_path,
        meta.before_config.as_deref().map(|name| before.join(name)),
    )?;
    let mut restored_files = Vec::new();
    let mut removed_files = Vec::new();
    for entry in &meta.files {
        match entry.before.as_deref() {
            Some(name) => {
                restore(&entry.path, Some(before.join(name)))?;
                restored_files.push(entry.path.clone());
            }
            None => {
                if entry.path.exists() {
                    fs::remove_file(&entry.path)?;
                }
                removed_files.push(entry.path.clone());
            }
        }
    }
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir(paths::rollback_dir(root, ""));
    Ok(RollbackReport {
        client,
        config: meta.config_path,
        restored_files,
        removed_files,
    })
}

fn restore(target: &Path, backup: Option<PathBuf>) -> Result<()> {
    match backup {
        Some(backup) => {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(backup, target)?;
        }
        None => {
            if target.exists() {
                fs::remove_file(target)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::*;

    #[test]
    fn lock_is_exclusive_and_reclaims_a_stale_owner() {
        let directory = tempfile::tempdir().expect("tempdir");
        let first = InstallLock::acquire_for(directory.path(), Duration::from_millis(50))
            .expect("first lock");
        assert!(InstallLock::acquire_for(directory.path(), Duration::from_millis(50)).is_err());
        drop(first);

        let path = paths::install_lock(directory.path());
        fs::write(&path, format!("1 {}", now_unix().saturating_sub(600))).expect("stale lock");
        let _reclaimed = InstallLock::acquire_for(directory.path(), Duration::from_millis(50))
            .expect("stale lock reclaimed");
    }

    #[test]
    fn snapshot_restores_owned_files_and_configuration() {
        let directory = tempfile::tempdir().expect("tempdir");
        let config = paths::codex_config(directory.path());
        let managed = paths::codex_hooks(directory.path());
        fs::create_dir_all(config.parent().expect("parent")).expect("directory");
        fs::write(&config, "before").expect("config");
        fs::write(&managed, "before").expect("managed");
        let mut snapshot = Snapshot::capture(
            directory.path(),
            Client::Codex,
            &config,
            std::slice::from_ref(&managed),
        )
        .expect("capture");
        fs::write(&config, "after").expect("config");
        fs::write(&managed, "after").expect("managed");
        snapshot.commit().expect("commit");

        let report = rollback(directory.path(), Client::Codex).expect("rollback");
        assert_eq!(fs::read_to_string(&config).expect("config"), "before");
        assert_eq!(fs::read_to_string(&managed).expect("managed"), "before");
        assert_eq!(report.restored_files, vec![managed]);
    }

    #[test]
    fn rollback_refuses_concurrent_edits() {
        let directory = tempfile::tempdir().expect("tempdir");
        let config = paths::codex_config(directory.path());
        fs::create_dir_all(config.parent().expect("parent")).expect("directory");
        fs::write(&config, "before").expect("config");
        let mut snapshot = Snapshot::capture(
            directory.path(),
            Client::Codex,
            &config,
            &[paths::codex_hooks(directory.path())],
        )
        .expect("capture");
        fs::write(&config, "after").expect("config");
        snapshot.commit().expect("commit");
        fs::write(&config, "user edit").expect("user edit");
        let error = rollback(directory.path(), Client::Codex).expect_err("must refuse");
        assert!(error.to_string().contains("concurrent edits"), "{error}");
        assert_eq!(fs::read_to_string(&config).expect("config"), "user edit");
    }
}
