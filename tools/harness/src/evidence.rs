//! Immutable verification evidence: fingerprinting, persistence, staleness.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};

use crate::error::Result;
use crate::gates::GateOutcome;
use crate::model::{
    EvidenceLevel, EvidenceRecord, EvidenceStatus, Fingerprint, Gate, GatesFile, Requirement,
    SCHEMA, Task,
};
use crate::store::{Harness, compact_now, now_rfc3339, sha256_hex};

const IGNORED_DIRECTORIES: [&str; 4] = ["target", ".git", ".harness", "node_modules"];

/// Fingerprint implementation inputs and the resolved dependency closure of
/// their owning Cargo packages. Unrelated workspace package lockfile changes
/// do not invalidate this requirement's evidence.
///
/// Unrelated requirements and gates are deliberately excluded so that editing
/// one requirement never invalidates another requirement's evidence.
pub fn fingerprint(
    h: &Harness,
    requirement: &Requirement,
    gates: &GatesFile,
) -> Result<Fingerprint> {
    let mut files = BTreeMap::new();
    let mut paths = Vec::new();
    for item in &requirement.implementation {
        paths.push(PathBuf::from(item));
    }
    for item in &requirement.source_dependencies {
        paths.push(PathBuf::from(item));
    }
    for path in paths {
        collect(&h.root, &path, &mut files)?;
    }
    collect_cargo_dependencies(h, requirement, &mut files)?;

    let mut hasher = Sha256::new();
    for (path, digest) in &files {
        hasher.update(path.as_bytes());
        hasher.update(b"\0");
        hasher.update(digest.as_bytes());
        hasher.update(b"\n");
    }
    hasher.update(b"requirement\0");
    hasher.update(sha256_hex(&serde_json::to_vec(requirement)?).as_bytes());
    hasher.update(b"\n");
    for gate_id in &requirement.gates {
        hasher.update(b"gate\0");
        hasher.update(gate_id.as_bytes());
        hasher.update(b"\0");
        match gates.by_id(gate_id) {
            Some(gate) => hasher.update(sha256_hex(&serde_json::to_vec(gate)?).as_bytes()),
            None => hasher.update(b"missing"),
        }
        hasher.update(b"\n");
    }

    Ok(Fingerprint {
        revision: h.git_revision(),
        files,
        digest: format!("{:x}", hasher.finalize()),
    })
}

fn collect_cargo_dependencies(
    h: &Harness,
    requirement: &Requirement,
    files: &mut BTreeMap<String, String>,
) -> Result<()> {
    if !h.root.join("Cargo.toml").is_file() {
        return Ok(());
    }
    let output = Command::new("cargo")
        .args(["metadata", "--offline", "--locked", "--format-version", "1"])
        .current_dir(&h.root)
        .output()?;
    if !output.status.success() {
        return Err(crate::error::HarnessError::Config(format!(
            "cargo metadata failed while fingerprinting {}: {}",
            requirement.id,
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let metadata: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    let workspace_manifest = fs::read_to_string(h.root.join("Cargo.toml"))?;
    let workspace_manifest: toml::Value = toml::from_str(&workspace_manifest)?;
    let workspace_config = serde_json::json!({
        "workspace_lints": workspace_manifest
            .get("workspace")
            .and_then(|workspace| workspace.get("lints")),
        "profile": workspace_manifest.get("profile"),
    });
    files.insert(
        "cargo-workspace-config".to_owned(),
        sha256_hex(&serde_json::to_vec(&workspace_config)?),
    );
    let packages = metadata["packages"].as_array().ok_or_else(|| {
        crate::error::HarnessError::Config("cargo metadata omitted packages".to_owned())
    })?;
    let nodes = metadata["resolve"]["nodes"].as_array().ok_or_else(|| {
        crate::error::HarnessError::Config("cargo metadata omitted dependency graph".to_owned())
    })?;
    let implementation_paths = requirement
        .implementation
        .iter()
        .map(|path| {
            h.root
                .join(path)
                .canonicalize()
                .unwrap_or_else(|_| h.root.join(path))
        })
        .collect::<Vec<_>>();
    let targets_root = h.root.canonicalize().unwrap_or_else(|_| h.root.clone());
    let package_by_id = packages
        .iter()
        .filter_map(|package| package["id"].as_str().map(|id| (id.to_owned(), package)))
        .collect::<BTreeMap<_, _>>();
    let node_by_id = nodes
        .iter()
        .filter_map(|node| node["id"].as_str().map(|id| (id.to_owned(), node)))
        .collect::<BTreeMap<_, _>>();
    let mut pending = Vec::new();
    for package in packages {
        let targets = package["targets"].as_array().into_iter().flatten();
        if targets.into_iter().any(|target| {
            target["src_path"].as_str().is_some_and(|src| {
                let src = Path::new(src)
                    .canonicalize()
                    .unwrap_or_else(|_| PathBuf::from(src));
                implementation_paths
                    .iter()
                    .any(|implementation| src.starts_with(implementation))
            })
        }) && let Some(id) = package["id"].as_str()
        {
            pending.push(id.to_owned());
        }
    }
    let mut closure = BTreeMap::<String, ()>::new();
    while let Some(id) = pending.pop() {
        if closure.insert(id.clone(), ()).is_some() {
            continue;
        }
        if let Some(node) = node_by_id.get(&id)
            && let Some(dependencies) = node["deps"].as_array()
        {
            for dependency in dependencies {
                if let Some(package_id) = dependency["pkg"].as_str() {
                    pending.push(package_id.to_owned());
                }
            }
        }
    }
    for id in closure.keys() {
        let Some(package) = package_by_id.get(id) else {
            continue;
        };
        let node = node_by_id.get(id);
        let identity = serde_json::json!({
            "id": id,
            "features": node.map(|node| &node["features"]),
        });
        files.insert(
            format!("cargo-package:{id}"),
            sha256_hex(&serde_json::to_vec(&identity)?),
        );
        let manifest = PathBuf::from(package["manifest_path"].as_str().unwrap_or_default());
        if let Ok(relative) = manifest.strip_prefix(&targets_root) {
            files.insert(
                relative.to_string_lossy().replace('\\', "/"),
                sha256_hex(&fs::read(&manifest)?),
            );
        }
        if manifest.starts_with(&targets_root) {
            let package_root = manifest.parent().unwrap_or(&targets_root);
            for relative in [PathBuf::from("src"), PathBuf::from("build.rs")] {
                let path = package_root.join(relative);
                if path.exists() {
                    let relative = path
                        .strip_prefix(&targets_root)
                        .map_err(|error| crate::error::HarnessError::Config(error.to_string()))?;
                    collect(&h.root, relative, files)?;
                }
            }
        }
    }
    Ok(())
}

fn collect(root: &Path, relative: &Path, files: &mut BTreeMap<String, String>) -> Result<()> {
    let absolute = root.join(relative);
    let key = relative.to_string_lossy().replace('\\', "/");
    if absolute.is_dir() {
        // Mutable harness state must never fingerprint itself: task, state,
        // blocker, evidence, and evaluation documents change on every command.
        // Requirement and gate definitions are hashed per requirement instead.
        if relative == Path::new(".harness") {
            for name in ["config.toml", "skill-lock.json"] {
                let file = absolute.join(name);
                if file.is_file() {
                    files.insert(format!(".harness/{name}"), sha256_hex(&fs::read(file)?));
                }
            }
            return Ok(());
        }
        let mut entries: Vec<fs::DirEntry> =
            fs::read_dir(&absolute)?.collect::<std::io::Result<Vec<_>>>()?;
        entries.sort_by_key(|entry| entry.path());
        for entry in entries {
            let name = entry.file_name().to_string_lossy().into_owned();
            if IGNORED_DIRECTORIES.contains(&name.as_str()) {
                continue;
            }
            collect(root, &relative.join(name), files)?;
        }
    } else if absolute.is_file() {
        let bytes = fs::read(&absolute)?;
        files.insert(key, sha256_hex(&bytes));
    } else {
        files.insert(key, "missing".to_owned());
    }
    Ok(())
}

/// Build an evidence record from a gate outcome.
pub fn record_from_outcome(
    h: &Harness,
    requirement: &Requirement,
    task: &Task,
    gate: &Gate,
    outcome: &GateOutcome,
    fingerprint: &Fingerprint,
) -> Result<EvidenceRecord> {
    let stamp = compact_now();
    let id = format!("EV-{stamp}-{}", gate.id);
    Ok(EvidenceRecord {
        schema: SCHEMA,
        id,
        requirement: requirement.id.clone(),
        task: task.id.clone(),
        gate: gate.id.clone(),
        scope: gate.scope,
        level: gate.level,
        command: gate.command.clone(),
        exit_code: outcome.exit_code,
        status: outcome.status,
        started_at: now_rfc3339(),
        finished_at: now_rfc3339(),
        duration_ms: outcome.duration_ms,
        tool_versions: crate::gates::tool_versions(&h.root),
        fingerprint: fingerprint.clone(),
        summary: outcome.summary.clone(),
        artifacts: Vec::new(),
        limitations: requirement.limitations.clone(),
        output_tail: crate::gates::tail(&outcome.output, h.config.evidence.output_tail_lines),
    })
}

/// Persist an evidence record under `.harness/evidence/<task>/<id>.json`.
pub fn save(h: &Harness, record: &EvidenceRecord) -> Result<PathBuf> {
    let directory = h.evidence_dir().join(&record.task);
    fs::create_dir_all(&directory)?;
    let path = directory.join(format!("{}.json", record.id));
    let bytes = serde_json::to_vec_pretty(record)?;
    fs::write(&path, bytes)?;
    Ok(path)
}

/// Load every evidence record, skipping unparseable files.
pub fn load_all(h: &Harness) -> Result<Vec<EvidenceRecord>> {
    let mut records = Vec::new();
    let directory = h.evidence_dir();
    if !directory.is_dir() {
        return Ok(records);
    }
    for entry in fs::read_dir(&directory)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        for file in fs::read_dir(entry.path())? {
            let file = file?;
            if file
                .path()
                .extension()
                .and_then(|extension| extension.to_str())
                != Some("json")
            {
                continue;
            }
            if let Ok(text) = fs::read_to_string(file.path())
                && let Ok(record) = serde_json::from_str::<EvidenceRecord>(&text)
            {
                records.push(record);
            }
        }
    }
    records.sort_by(|left, right| left.started_at.cmp(&right.started_at));
    Ok(records)
}

/// Records for one task whose fingerprint still matches `digest`.
pub fn current_fresh<'a>(
    records: &'a [EvidenceRecord],
    task: &str,
    digest: &str,
) -> Vec<&'a EvidenceRecord> {
    records
        .iter()
        .filter(|record| record.task == task && record.fingerprint.digest == digest)
        .collect()
}

/// Records invalidated by a source change.
pub fn stale<'a>(
    records: &'a [EvidenceRecord],
    task: &str,
    digest: &str,
) -> Vec<&'a EvidenceRecord> {
    records
        .iter()
        .filter(|record| record.task == task && record.fingerprint.digest != digest)
        .collect()
}

/// Strongest fresh passing evidence level for a requirement.
pub fn level_for_requirement(
    records: &[EvidenceRecord],
    requirement: &str,
    digest: &str,
) -> Option<EvidenceLevel> {
    records
        .iter()
        .filter(|record| {
            record.requirement == requirement
                && record.fingerprint.digest == digest
                && record.status == EvidenceStatus::Pass
        })
        .map(|record| record.level)
        .max()
}

/// Latest evidence record for a task and optional gate.
pub fn latest<'a>(
    records: &'a [EvidenceRecord],
    task: &str,
    gate: Option<&str>,
) -> Option<&'a EvidenceRecord> {
    records
        .iter()
        .rfind(|record| record.task == task && gate.is_none_or(|gate| record.gate == gate))
}

/// Human summary of an evidence record.
pub fn describe(record: &EvidenceRecord) -> String {
    format!(
        "{} {} {} ({}, {} ms)",
        record.gate,
        match record.status {
            EvidenceStatus::Pass => "PASS",
            EvidenceStatus::Fail => "FAIL",
            EvidenceStatus::Blocked => "BLOCKED",
        },
        record.level.as_str(),
        record.started_at,
        record.duration_ms
    )
}
