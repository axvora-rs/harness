//! Restore only bytes recorded by the journal, including after an interrupted write.

use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{HarnessError, Result};

use super::{
    Client, RollbackReport, file_sha, paths, read_meta, recover_dirs, remove_dir, sync_parent,
    validation,
};

pub fn rollback(root: &Path, client: Client) -> Result<RollbackReport> {
    let dir = paths::rollback_dir(root, &client.to_string());
    recover_dirs(root, &dir)?;
    let meta = read_meta(&dir)?.ok_or_else(|| {
        HarnessError::Config(format!("no rollback snapshot for {client}; install first"))
    })?;
    validation::validate(root, client, &dir, &meta)?;
    let has_plan = meta.prepared || meta.committed || meta.after_config_sha.is_some();
    let config_expected = if meta.prepared {
        meta.planned_config_sha.as_ref()
    } else {
        meta.after_config_sha.as_ref()
    };
    check(
        &meta.config_path,
        meta.before_config_sha.as_ref(),
        config_expected,
        has_plan,
    )?;
    for entry in &meta.files {
        let expected = if meta.prepared {
            entry.planned_sha.as_ref()
        } else {
            entry.after_sha.as_ref()
        };
        check(&entry.path, entry.before_sha.as_ref(), expected, has_plan)?;
    }

    let before = dir.join("before");
    let mut restored_files = Vec::new();
    let mut removed_files = Vec::new();
    for entry in &meta.files {
        let expected = if meta.prepared {
            entry.planned_sha.as_ref()
        } else {
            entry.after_sha.as_ref()
        };
        check(&entry.path, entry.before_sha.as_ref(), expected, has_plan)?;
        restore(
            root,
            &entry.path,
            entry.before.as_deref().map(|name| before.join(name)),
        )?;
        if entry.before.is_some() {
            restored_files.push(entry.path.clone());
        } else {
            removed_files.push(entry.path.clone());
        }
    }
    check(
        &meta.config_path,
        meta.before_config_sha.as_ref(),
        config_expected,
        has_plan,
    )?;
    restore(
        root,
        &meta.config_path,
        meta.before_config.as_deref().map(|name| before.join(name)),
    )?;
    remove_dir(&dir)?;
    let previous = dir.with_extension("previous");
    if previous.try_exists()? {
        fs::rename(previous, &dir)?;
    }
    Ok(RollbackReport {
        client,
        config: meta.config_path,
        restored_files,
        removed_files,
    })
}

fn check(
    path: &Path,
    before: Option<&String>,
    expected: Option<&String>,
    has_plan: bool,
) -> Result<()> {
    let current = file_sha(path)?;
    if current.as_ref() != before && (!has_plan || current.as_ref() != expected) {
        return Err(HarnessError::Config(format!(
            "{} changed since install; refusing to overwrite concurrent edits",
            path.display()
        )));
    }
    Ok(())
}

fn restore(root: &Path, target: &Path, backup: Option<PathBuf>) -> Result<()> {
    paths::ensure_no_symlink(root, target)?;
    match backup {
        Some(backup) => {
            let bytes = fs::read(backup)?;
            if file_sha(target)?.as_deref() == Some(crate::store::sha256_hex(&bytes).as_str()) {
                return Ok(());
            }
            crate::store::write_replace(target, &bytes)
        }
        None => match fs::remove_file(target) {
            Ok(()) => sync_parent(target),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        },
    }
}
