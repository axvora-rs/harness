//! Incremental indexing, content hashing, and freshness verification.
//!
//! Tracks SHA-256 content digests, detects dirty working trees via git diff,
//! identifies stale index entries, and handles deleted or renamed files.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::process::Command;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{HarnessError, Result};

/// Manifest of indexed files and their verification fingerprints.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FreshnessManifest {
    pub version: u32,
    pub updated_at: String,
    pub entries: BTreeMap<String, FileFingerprint>,
}

/// Fingerprint of a single indexed file.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FileFingerprint {
    pub path: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub line_count: usize,
    pub indexed_at: String,
}

/// Status of index freshness across the workspace.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FreshnessReport {
    pub total_indexed: usize,
    pub fresh_count: usize,
    pub modified_count: usize,
    pub deleted_count: usize,
    pub untracked_count: usize,
    pub is_fresh: bool,
    pub modified_files: Vec<String>,
    pub deleted_files: Vec<String>,
}

impl FreshnessManifest {
    /// Load manifest from `.harness/context/index/freshness_manifest.json`.
    pub fn load(root: &Path) -> Result<Self> {
        let path = root.join(".harness/context/index/freshness_manifest.json");
        if !path.is_file() {
            return Ok(Self::default());
        }
        let content = fs::read_to_string(&path)?;
        let manifest: Self = serde_json::from_str(&content)?;
        Ok(manifest)
    }

    /// Save manifest to `.harness/context/index/freshness_manifest.json`.
    pub fn save(&self, root: &Path) -> Result<()> {
        let index_dir = root.join(".harness/context/index");
        fs::create_dir_all(&index_dir)?;
        let path = index_dir.join("freshness_manifest.json");
        let content = serde_json::to_string_pretty(self)?;
        fs::write(&path, content)?;
        Ok(())
    }

    /// Compute freshness against current disk files.
    pub fn check_freshness(&self, root: &Path) -> FreshnessReport {
        let mut fresh_count = 0;
        let mut modified = Vec::new();
        let mut deleted = Vec::new();

        for (rel_path, fp) in &self.entries {
            let full_path = root.join(rel_path);
            if !full_path.is_file() {
                deleted.push(rel_path.clone());
            } else if let Ok(current_sha) = hash_file(&full_path) {
                if current_sha == fp.sha256 {
                    fresh_count += 1;
                } else {
                    modified.push(rel_path.clone());
                }
            } else {
                modified.push(rel_path.clone());
            }
        }

        let is_fresh = modified.is_empty() && deleted.is_empty();

        FreshnessReport {
            total_indexed: self.entries.len(),
            fresh_count,
            modified_count: modified.len(),
            deleted_count: deleted.len(),
            untracked_count: 0,
            is_fresh,
            modified_files: modified,
            deleted_files: deleted,
        }
    }
}

/// Compute SHA-256 hash of a file on disk.
pub fn hash_file(path: &Path) -> Result<String> {
    let bytes = fs::read(path).map_err(|e| {
        HarnessError::Io(std::io::Error::other(format!(
            "failed to read file for hashing {}: {e}",
            path.display()
        )))
    })?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let digest = hasher.finalize();
    Ok(format!("{digest:x}"))
}

/// Query git diff for modified or untracked files relative to HEAD.
pub fn detect_dirty_files(root: &Path) -> BTreeSet<String> {
    let output = Command::new("git")
        .args(["status", "--porcelain=v1", "-z", "--untracked-files=all"])
        .current_dir(root)
        .output();

    if let Ok(out) = output
        && out.status.success()
    {
        parse_dirty_status(&out.stdout)
    } else {
        BTreeSet::new()
    }
}

// With -z, paths are unquoted and rename/copy entries have a second
// NUL-terminated path. Git reports the destination before the source.
fn parse_dirty_status(status: &[u8]) -> BTreeSet<String> {
    let mut dirty = BTreeSet::new();
    let mut records = status.split(|byte| *byte == 0);
    while let Some(record) = records.next() {
        if record.len() < 4 || record[2] != b' ' {
            continue;
        }
        dirty.insert(String::from_utf8_lossy(&record[3..]).into_owned());
        if record[..2]
            .iter()
            .any(|status| matches!(status, b'R' | b'C'))
            && let Some(source) = records.next()
            && !source.is_empty()
            && record[..2].contains(&b'R')
        {
            dirty.insert(String::from_utf8_lossy(source).into_owned());
        }
    }
    dirty
}

/// Update freshness manifest for a given list of indexed files.
pub fn update_manifest(root: &Path, indexed_files: &[String]) -> Result<FreshnessManifest> {
    let mut manifest = FreshnessManifest::load(root).unwrap_or_default();
    manifest.version = 1;
    manifest.updated_at = crate::store::now_rfc3339();

    for rel_path in indexed_files {
        let full_path = root.join(rel_path);
        if full_path.is_file() {
            if let Ok(sha) = hash_file(&full_path) {
                let metadata = fs::metadata(&full_path).ok();
                let size = metadata.map(|m| m.len()).unwrap_or(0);
                let line_count = fs::read_to_string(&full_path)
                    .map(|s| s.lines().count())
                    .unwrap_or(0);

                manifest.entries.insert(
                    rel_path.clone(),
                    FileFingerprint {
                        path: rel_path.clone(),
                        sha256: sha,
                        size_bytes: size,
                        line_count,
                        indexed_at: crate::store::now_rfc3339(),
                    },
                );
            }
        } else {
            manifest.entries.remove(rel_path);
        }
    }

    manifest.save(root)?;
    Ok(manifest)
}
