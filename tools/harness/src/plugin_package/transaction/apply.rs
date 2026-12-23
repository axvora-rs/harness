use std::fs;
use std::path::Path;

use super::{HarnessError, Result, file_sha, paths, sha256_hex};

pub(super) fn apply_file(
    root: &Path,
    path: &Path,
    before: Option<&String>,
    planned: Option<&String>,
    bytes: Option<&[u8]>,
) -> Result<()> {
    paths::ensure_no_symlink(root, path)?;
    if file_sha(path)?.as_ref() != before || bytes.map(sha256_hex).as_ref() != planned {
        return Err(HarnessError::Config(format!(
            "{} changed during installation; run plugin rollback",
            path.display()
        )));
    }
    if before == planned {
        return Ok(());
    }
    match bytes {
        Some(bytes) => crate::store::write_replace(path, bytes),
        None => {
            fs::remove_file(path)?;
            sync_parent(path)
        }
    }
}

pub(super) fn sync_parent(path: &Path) -> Result<()> {
    #[cfg(unix)]
    if let Some(parent) = path.parent() {
        fs::File::open(parent)?.sync_all()?;
    }
    Ok(())
}
