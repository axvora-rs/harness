//! Git worktree isolation for leased tasks.

use std::path::PathBuf;
use std::process::Command;

use crate::error::{HarnessError, Result};
use crate::store::Harness;

/// Create or return the isolated worktree owned by the current task session.
/// Creation requires a committed source baseline; harness coordination files
/// are shared state and are excluded from the cleanliness check.
pub fn create(h: &Harness, task_id: &str) -> Result<PathBuf> {
    let session = h.current_session_id()?;
    let snapshot = h.snapshot_full()?;
    let task = snapshot
        .tasks
        .by_id(task_id)
        .ok_or_else(|| HarnessError::Usage(format!("unknown task {task_id}")))?;
    let lease = task
        .lease
        .as_ref()
        .filter(|lease| lease.session == session)
        .ok_or_else(|| HarnessError::Blocked(format!("{task_id} is not leased by this session")))?;
    if let Some(path) = &lease.worktree_path {
        let path = PathBuf::from(path);
        if path.is_dir() {
            return Ok(path);
        }
    }
    ensure_clean_source_baseline(h)?;

    let configured_root = PathBuf::from(&h.config.execution.worktree_root);
    let worktree_root = if configured_root.is_absolute() {
        configured_root
    } else {
        h.root.join(configured_root)
    };
    std::fs::create_dir_all(&worktree_root)?;
    let path = worktree_root.join(format!(
        "{}-{}",
        safe_component(task_id),
        safe_component(&session)
    ));
    if path.exists() {
        return Err(HarnessError::Refused(format!(
            "worktree path already exists: {}",
            path.display()
        )));
    }
    let output = Command::new("git")
        .arg("-C")
        .arg(&h.root)
        .args(["worktree", "add", "--detach"])
        .arg(&path)
        .arg("HEAD")
        .output()?;
    if !output.status.success() {
        return Err(HarnessError::State(format!(
            "git worktree add failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let stored_path = path.to_string_lossy().into_owned();
    let update = h.mutate_full(|snapshot| {
        let task = snapshot
            .tasks
            .by_id_mut(task_id)
            .ok_or_else(|| HarnessError::Usage(format!("unknown task {task_id}")))?;
        let lease = task
            .lease
            .as_mut()
            .filter(|lease| lease.session == session)
            .ok_or_else(|| HarnessError::Blocked(format!("{task_id} lease changed")))?;
        lease.worktree_path = Some(stored_path.clone());
        Ok(())
    });
    if let Err(error) = update {
        let _ = Command::new("git")
            .arg("-C")
            .arg(&h.root)
            .args(["worktree", "remove"])
            .arg(&path)
            .status();
        return Err(error);
    }
    Ok(path)
}

fn ensure_clean_source_baseline(h: &Harness) -> Result<()> {
    let output = Command::new("git")
        .arg("-C")
        .arg(&h.root)
        .args([
            "status",
            "--porcelain",
            "--untracked-files=all",
            "--",
            ".",
            ":(exclude).harness/**",
        ])
        .output()?;
    if !output.status.success() {
        return Err(HarnessError::State(
            "cannot inspect Git worktree state".to_owned(),
        ));
    }
    if !output.stdout.is_empty() {
        return Err(HarnessError::Refused(
            "task worktrees require a committed source baseline; shared source changes are present"
                .to_owned(),
        ));
    }
    Ok(())
}

fn safe_component(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '-'
            }
        })
        .collect()
}
