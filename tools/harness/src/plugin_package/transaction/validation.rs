//! Treat persisted rollback metadata as untrusted before reading or restoring files.

use std::path::Path;

use crate::error::{HarnessError, Result};

use super::{Client, Meta, file_sha, paths};

pub(super) fn validate(root: &Path, client: Client, dir: &Path, meta: &Meta) -> Result<()> {
    let config_allowed = match client {
        Client::Opencode => {
            meta.config_path == root.join(".opencode/opencode.json")
                || meta.config_path == root.join("opencode.json")
        }
        Client::Codex => meta.config_path == paths::codex_config(root),
    };
    let managed = paths::managed_files(root, client);
    if meta.client != client.to_string()
        || !config_allowed
        || meta.files.len() != managed.len()
        || !meta
            .files
            .iter()
            .zip(&managed)
            .all(|(entry, path)| entry.path == *path)
    {
        return Err(HarnessError::Config(
            "rollback snapshot contains unexpected paths".to_owned(),
        ));
    }
    for path in [&meta.config_path, &dir.join("before/config")]
        .into_iter()
        .chain(managed.iter())
    {
        paths::ensure_no_symlink(root, path)?;
    }
    if meta.before_config.as_deref() != meta.before_config_sha.as_ref().map(|_| "config") {
        return Err(HarnessError::Config(
            "invalid rollback configuration backup".to_owned(),
        ));
    }
    if meta.before_config.is_some()
        && file_sha(&dir.join("before/config"))? != meta.before_config_sha
    {
        return Err(HarnessError::Config(
            "rollback configuration backup is corrupt".to_owned(),
        ));
    }
    for (index, entry) in meta.files.iter().enumerate() {
        let name = format!("file-{index}");
        let backup = dir.join("before").join(&name);
        paths::ensure_no_symlink(root, &backup)?;
        if entry.before.as_deref() != entry.before_sha.as_ref().map(|_| name.as_str())
            || (entry.before.is_some() && file_sha(&backup)? != entry.before_sha)
        {
            return Err(HarnessError::Config(
                "rollback file backup is corrupt".to_owned(),
            ));
        }
    }
    Ok(())
}
