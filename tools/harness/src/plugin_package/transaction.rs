//! Installation transactions: an exclusive project lock plus a rollback
//! snapshot with hash-checked restoration.
//!
//! The snapshot is written *before* configuration is mutated, so a crash
//! leaves either the previous state or an incomplete snapshot that the next
//! install reuses. Rollback refuses to overwrite changes made after install.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::error::{HarnessError, Result};
use crate::store::sha256_hex;

use super::Client;
use super::paths;

mod validation;

/// Exclusive project-local installation lock, released on drop.
pub struct InstallLock {
    _file: fs::File,
}

impl InstallLock {
    /// Acquire with the default five-second budget.
    pub fn acquire(root: &Path) -> Result<Self> {
        Self::acquire_for(root, Duration::from_secs(5))
    }

    /// Acquire the OS lock or fail after `timeout`.
    pub fn acquire_for(root: &Path, timeout: Duration) -> Result<Self> {
        let path = paths::install_lock(root);
        paths::ensure_no_symlink(root, &path)?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        // Keep the inode in place: unlinking a lock file permits two owners.
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)?;
        let deadline = Instant::now() + timeout;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Self { _file: file }),
                Err(fs::TryLockError::WouldBlock) => {
                    if Instant::now() >= deadline {
                        return Err(HarnessError::Budget(format!(
                            "plugin installation lock is held: {}",
                            path.display()
                        )));
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(fs::TryLockError::Error(error)) => return Err(error.into()),
            }
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct FileEntry {
    path: PathBuf,
    before: Option<String>,
    before_sha: Option<String>,
    #[serde(default)]
    planned_sha: Option<String>,
    after_sha: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Meta {
    client: String,
    version: String,
    config_path: PathBuf,
    before_config: Option<String>,
    before_config_sha: Option<String>,
    #[serde(default)]
    planned_config_sha: Option<String>,
    #[serde(default)]
    prepared: bool,
    #[serde(default)]
    committed: bool,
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

mod apply;
mod restore;
use apply::{apply_file, sync_parent};
#[cfg(test)]
mod tests;
pub use restore::rollback;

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
    crate::store::write_replace(
        &dir.join("meta.json"),
        serde_json::to_string_pretty(meta)?.as_bytes(),
    )
}

fn file_sha(path: &Path) -> Result<Option<String>> {
    Ok(read_optional(path)?.as_deref().map(sha256_hex))
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub(super) type Originals = (Option<String>, Vec<Option<String>>);

pub(super) fn originals(config: &Path, files: &[PathBuf]) -> Result<Originals> {
    Ok((
        file_sha(config)?,
        files
            .iter()
            .map(|path| file_sha(path))
            .collect::<Result<_>>()?,
    ))
}

fn remove_dir(path: &Path) -> Result<()> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn recover_dirs(root: &Path, dir: &Path) -> Result<()> {
    let previous = dir.with_extension("previous");
    let staging = dir.with_extension("staging");
    for path in [dir, &previous, &staging] {
        paths::ensure_no_symlink(root, path)?;
    }
    if !dir.try_exists()? && previous.try_exists()? {
        fs::rename(&previous, dir)?;
    }
    if read_meta(dir)?.is_some_and(|meta| meta.committed || meta.after_config_sha.is_some()) {
        remove_dir(&previous)?;
    }
    remove_dir(&staging)
}

pub(super) fn ensure_ready(root: &Path, client: Client) -> Result<()> {
    let dir = paths::rollback_dir(root, &client.to_string());
    recover_dirs(root, &dir)?;
    if dir.try_exists()? {
        let meta = read_meta(&dir)?.ok_or_else(|| {
            HarnessError::Config(
                "missing plugin journal; inspect the rollback directory".to_owned(),
            )
        })?;
        validation::validate(root, client, &dir, &meta)?;
        if !meta.committed && meta.after_config_sha.is_none() {
            return Err(HarnessError::Config(
                "incomplete plugin install; run plugin rollback first".to_owned(),
            ));
        }
    }
    Ok(())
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
        recover_dirs(root, &dir)?;
        for path in [config_path]
            .into_iter()
            .chain(managed.iter().map(PathBuf::as_path))
        {
            paths::ensure_no_symlink(root, path)?;
        }
        if let Some(meta) = read_meta(&dir)? {
            validation::validate(root, client, &dir, &meta)?;
            if !meta.committed && meta.after_config_sha.is_none() {
                return Err(HarnessError::Config(
                    "incomplete plugin install; run plugin rollback first".to_owned(),
                ));
            }
        }
        let config_bytes = read_optional(config_path)?;
        let managed_bytes = managed
            .iter()
            .map(|path| read_optional(path))
            .collect::<Result<Vec<_>>>()?;
        let staging = dir.with_extension("staging");
        let before = staging.join("before");
        fs::create_dir_all(&before)?;
        if let Some(bytes) = &config_bytes {
            crate::store::write_replace(&before.join("config"), bytes)?;
        }
        let mut files = Vec::new();
        for (index, (path, bytes)) in managed.iter().zip(managed_bytes).enumerate() {
            let name = format!("file-{index}");
            if let Some(bytes) = &bytes {
                crate::store::write_replace(&before.join(&name), bytes)?;
            }
            files.push(FileEntry {
                path: path.clone(),
                before: bytes.as_ref().map(|_| name),
                before_sha: bytes.as_deref().map(sha256_hex),
                planned_sha: None,
                after_sha: None,
            });
        }
        let meta = Meta {
            client: client.to_string(),
            version: super::PLUGIN_VERSION.to_owned(),
            config_path: config_path.to_path_buf(),
            before_config: config_bytes.as_ref().map(|_| "config".to_owned()),
            before_config_sha: config_bytes.as_deref().map(sha256_hex),
            planned_config_sha: None,
            prepared: false,
            committed: false,
            after_config_sha: None,
            files,
        };
        write_meta(&staging, &meta)?;
        let previous = dir.with_extension("previous");
        let had_previous = dir.try_exists()?;
        if had_previous {
            fs::rename(&dir, &previous)?;
        }
        if let Err(error) = fs::rename(&staging, &dir) {
            if had_previous {
                fs::rename(&previous, &dir)?;
            }
            return Err(error.into());
        }
        Ok(Self { dir, meta })
    }

    pub(super) fn originals(&self) -> Originals {
        (
            self.meta.before_config_sha.clone(),
            self.meta
                .files
                .iter()
                .map(|file| file.before_sha.clone())
                .collect(),
        )
    }

    /// Persist the intended bytes before changing any project file.
    pub fn prepare(
        &mut self,
        config: Option<&[u8]>,
        files: &[(PathBuf, Option<Vec<u8>>)],
        expected: &Originals,
    ) -> Result<()> {
        if &self.originals() != expected
            || files.len() != self.meta.files.len()
            || !files
                .iter()
                .zip(&self.meta.files)
                .all(|((path, _), entry)| *path == entry.path)
        {
            return Err(HarnessError::Config(
                "project changed while preparing install; retry after reviewing edits".to_owned(),
            ));
        }
        self.meta.planned_config_sha = config.map(sha256_hex);
        for ((_, bytes), entry) in files.iter().zip(&mut self.meta.files) {
            entry.planned_sha = bytes.as_deref().map(sha256_hex);
        }
        self.meta.prepared = true;
        write_meta(&self.dir, &self.meta)
    }

    pub fn apply(
        &self,
        root: &Path,
        config: Option<&[u8]>,
        files: &[(PathBuf, Option<Vec<u8>>)],
    ) -> Result<()> {
        if !self.meta.prepared || files.len() != self.meta.files.len() {
            return Err(HarnessError::Config(
                "installation journal is not prepared".to_owned(),
            ));
        }
        for ((path, bytes), entry) in files.iter().zip(&self.meta.files) {
            if *path != entry.path {
                return Err(HarnessError::Config(
                    "installation journal path mismatch".to_owned(),
                ));
            }
            apply_file(
                root,
                path,
                entry.before_sha.as_ref(),
                entry.planned_sha.as_ref(),
                bytes.as_deref(),
            )?;
        }
        apply_file(
            root,
            &self.meta.config_path,
            self.meta.before_config_sha.as_ref(),
            self.meta.planned_config_sha.as_ref(),
            config,
        )
    }

    /// Record the verified post-install hashes.
    pub fn commit(&mut self) -> Result<()> {
        if !self.meta.prepared || file_sha(&self.meta.config_path)? != self.meta.planned_config_sha
        {
            return Err(HarnessError::Config(
                "configuration changed before commit; run plugin rollback".to_owned(),
            ));
        }
        for entry in &self.meta.files {
            if file_sha(&entry.path)? != entry.planned_sha {
                return Err(HarnessError::Config(
                    "managed file changed before commit; run plugin rollback".to_owned(),
                ));
            }
        }
        self.meta
            .after_config_sha
            .clone_from(&self.meta.planned_config_sha);
        for entry in &mut self.meta.files {
            entry.after_sha.clone_from(&entry.planned_sha);
        }
        self.meta.committed = true;
        write_meta(&self.dir, &self.meta)?;
        remove_dir(&self.dir.with_extension("previous"))
    }
}
