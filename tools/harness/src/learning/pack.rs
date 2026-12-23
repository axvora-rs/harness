//! Portable, versioned AXVORA knowledge packs.
//!
//! A pack is a checksummed local JSON document. Import never promotes
//! knowledge: artifacts enter as CANDIDATE (or STALE when incompatible) and
//! must be revalidated and approved in the importing project. A pack ledger
//! supports auditable rollback without deleting history.

use std::collections::BTreeSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::artifact::KnowledgeArtifact;
use super::model::{LEARNING_SCHEMA, LifecycleState, Scope};
use super::pack_integrity::{compute_checksum, ensure_no_redactable_material};
use super::pack_ledger::record_import;
use super::provenance::{compatibility, portable_content_is_safe};
use super::reflect::artifact_fingerprint;
use super::store::{new_id, read_artifacts};
use crate::error::{HarnessError, Result};
use crate::store::{Harness, compact_now, now_rfc3339, write_atomic};

/// Pack format identifier.
pub const PACK_FORMAT: &str = "axvora.knowledge.pack.v1";
/// Maximum artifacts in one pack.
pub const MAX_PACK_ARTIFACTS: usize = 500;
/// Maximum bytes read from a pack file.
pub const MAX_PACK_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PackFile {
    #[serde(default = "schema")]
    pub schema: u32,
    pub format: String,
    #[serde(default)]
    pub id: String,
    pub created_at: String,
    pub harness_version: String,
    #[serde(default)]
    pub axvora_versions: Vec<String>,
    pub scope: Scope,
    #[serde(default)]
    pub capability_ids: Vec<String>,
    #[serde(default)]
    pub artifacts: Vec<KnowledgeArtifact>,
    #[serde(default)]
    pub checksum: String,
}

fn schema() -> u32 {
    LEARNING_SCHEMA
}

/// Export selection.
#[derive(Clone, Debug, Default)]
pub struct ExportOptions {
    pub ecosystem: bool,
    pub all_states: bool,
    pub artifact_ids: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PackSummary {
    pub id: String,
    pub path: String,
    pub scope: String,
    pub artifacts: usize,
    pub axvora_versions: Vec<String>,
}

/// Import selection.
#[derive(Clone, Debug, Default)]
pub struct ImportOptions {
    pub dry_run: bool,
    pub allow_incompatible: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct PackValidation {
    pub pack_id: String,
    pub artifacts: usize,
    pub scope: String,
    pub compatible_artifacts: usize,
    pub incompatible_artifacts: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct PackImport {
    pub pack_id: String,
    pub imported: Vec<String>,
    pub duplicates: Vec<String>,
    pub stale: Vec<String>,
    pub dry_run: bool,
}

fn read_pack(path: &Path) -> Result<PackFile> {
    let size = std::fs::metadata(path)?.len();
    if size > MAX_PACK_BYTES {
        return Err(HarnessError::Usage(format!(
            "pack is {size} bytes; maximum is {MAX_PACK_BYTES}"
        )));
    }
    let text = std::fs::read_to_string(path)?;
    let pack: PackFile = serde_json::from_str(&text)?;
    if pack.format != PACK_FORMAT {
        return Err(HarnessError::Usage(format!(
            "{} is not an {PACK_FORMAT} document",
            path.display()
        )));
    }
    if pack.schema != LEARNING_SCHEMA {
        return Err(HarnessError::Usage(format!(
            "unsupported knowledge pack schema {}",
            pack.schema
        )));
    }
    Ok(pack)
}

fn current_version(h: &Harness) -> String {
    super::experience::detect_axvora_version(h.root()).unwrap_or_default()
}

/// Export trusted knowledge into a portable pack. Project knowledge never
/// leaves as ecosystem knowledge: the requested scope selects exactly the
/// matching artifacts.
pub fn export(h: &Harness, out: &Path, options: ExportOptions) -> Result<PackSummary> {
    let scope = if options.ecosystem {
        Scope::Ecosystem
    } else {
        Scope::project(&h.config.project)
    };
    let store = h.with_exclusive_lock(|| read_artifacts(h))?;
    let mut artifacts = Vec::new();
    for artifact in &store.artifacts {
        if artifact.scope != scope || artifact.quarantine.is_some() {
            continue;
        }
        let selected = if options.artifact_ids.is_empty() {
            artifact.state == LifecycleState::Active
                || (options.all_states
                    && matches!(
                        artifact.state,
                        LifecycleState::Approved | LifecycleState::Validated
                    ))
        } else {
            options.artifact_ids.contains(&artifact.id)
        };
        if !selected {
            continue;
        }
        if !matches!(
            artifact.state,
            LifecycleState::Active | LifecycleState::Approved | LifecycleState::Validated
        ) {
            return Err(HarnessError::Refused(format!(
                "{} is {}; only ACTIVE, APPROVED, or VALIDATED knowledge can be packed",
                artifact.id,
                artifact.state.as_str()
            )));
        }
        portable_content_is_safe(artifact)?;
        ensure_no_redactable_material(artifact)?;
        artifacts.push(artifact.clone());
    }
    if artifacts.is_empty() {
        return Err(HarnessError::Usage(format!(
            "no {} artifacts selected for export",
            scope.label()
        )));
    }
    artifacts.sort_by(|left, right| left.id.cmp(&right.id));
    let axvora_versions: BTreeSet<String> = artifacts
        .iter()
        .flat_map(|artifact| artifact.applicability.axvora_versions.iter().cloned())
        .collect();
    let capability_ids: BTreeSet<String> = artifacts
        .iter()
        .flat_map(|artifact| artifact.applicability.capability_ids.iter().cloned())
        .collect();
    let mut pack = PackFile {
        schema: LEARNING_SCHEMA,
        format: PACK_FORMAT.to_owned(),
        id: String::new(),
        created_at: now_rfc3339(),
        harness_version: env!("CARGO_PKG_VERSION").to_owned(),
        axvora_versions: axvora_versions.into_iter().collect(),
        scope: scope.clone(),
        capability_ids: capability_ids.into_iter().collect(),
        artifacts,
        checksum: String::new(),
    };
    pack.checksum = compute_checksum(&pack)?;
    pack.id = format!("PACK-{}-{}", compact_now(), &pack.checksum[..8]);
    write_atomic(out, &serde_json::to_vec_pretty(&pack)?)?;
    Ok(PackSummary {
        id: pack.id,
        path: out.display().to_string(),
        scope: pack.scope.label(),
        artifacts: pack.artifacts.len(),
        axvora_versions: pack.axvora_versions,
    })
}

/// Validate structure, checksum, content safety, scope, and version
/// compatibility without writing anything.
pub fn validate(h: &Harness, path: &Path, strict: bool) -> Result<PackValidation> {
    validate_pack(h, &read_pack(path)?, strict)
}

fn validate_pack(h: &Harness, pack: &PackFile, strict: bool) -> Result<PackValidation> {
    let expected = compute_checksum(pack)?;
    if expected != pack.checksum {
        return Err(HarnessError::Refused(format!(
            "{} checksum mismatch: pack may have been modified",
            pack.id
        )));
    }
    if pack.artifacts.len() > MAX_PACK_ARTIFACTS {
        return Err(HarnessError::Usage(format!(
            "pack has {} artifacts; maximum is {MAX_PACK_ARTIFACTS}",
            pack.artifacts.len()
        )));
    }
    let version = current_version(h);
    let mut report = PackValidation {
        pack_id: pack.id.clone(),
        artifacts: pack.artifacts.len(),
        scope: pack.scope.label(),
        ..PackValidation::default()
    };
    report.warnings.push(
        "checksum verifies integrity only; it does not authenticate the pack author".to_owned(),
    );
    let mut seen = BTreeSet::new();
    for artifact in &pack.artifacts {
        if !seen.insert(artifact.id.clone()) {
            return Err(HarnessError::Refused(format!(
                "pack repeats artifact id {}",
                artifact.id
            )));
        }
        if artifact.scope != pack.scope {
            return Err(HarnessError::Refused(format!(
                "{} is scoped to {} but the pack is {}",
                artifact.id,
                artifact.scope.label(),
                pack.scope.label()
            )));
        }
        if let Scope::Project { project } = &artifact.scope
            && project != &h.config.project
        {
            return Err(HarnessError::Refused(format!(
                "{} belongs to project {project}, not {}; project knowledge stays isolated",
                artifact.id, h.config.project
            )));
        }
        if !artifact.provenance.is_complete() {
            return Err(HarnessError::Refused(format!(
                "{} has incomplete provenance",
                artifact.id
            )));
        }
        portable_content_is_safe(artifact)?;
        ensure_no_redactable_material(artifact)?;
        if compatibility(&artifact.applicability.axvora_versions, &version).is_incompatible() {
            report.incompatible_artifacts.push(artifact.id.clone());
        } else {
            report.compatible_artifacts += 1;
        }
    }
    if strict && !report.incompatible_artifacts.is_empty() {
        return Err(HarnessError::Refused(format!(
            "pack has artifacts incompatible with AXVORA {version}: {}",
            report.incompatible_artifacts.join(", ")
        )));
    }
    if !report.incompatible_artifacts.is_empty() {
        report.warnings.push(format!(
            "{} artifacts are incompatible with AXVORA {version} and will import as STALE",
            report.incompatible_artifacts.len()
        ));
    }
    Ok(report)
}

/// Import a validated pack as staged knowledge. Never ACTIVE.
pub fn import(h: &Harness, path: &Path, options: ImportOptions) -> Result<PackImport> {
    let pack = read_pack(path)?;
    let validation = validate_pack(h, &pack, false)?;
    if !validation.incompatible_artifacts.is_empty() && !options.allow_incompatible {
        return Err(HarnessError::Refused(format!(
            "pack has incompatible artifacts ({}); pass --allow-incompatible to stage them as STALE",
            validation.incompatible_artifacts.join(", ")
        )));
    }
    let version = current_version(h);
    h.with_exclusive_lock(|| {
        let mut report = PackImport {
            pack_id: pack.id.clone(),
            dry_run: options.dry_run,
            ..PackImport::default()
        };
        let mut batch = Vec::new();
        let mut incompatible_flags = Vec::new();
        for artifact in &pack.artifacts {
            let incompatible =
                compatibility(&artifact.applicability.axvora_versions, &version).is_incompatible();
            let mut staged = artifact.clone();
            staged.state = if incompatible {
                LifecycleState::Stale
            } else {
                LifecycleState::Candidate
            };
            staged.approval = None;
            staged.effectiveness = Default::default();
            staged.quarantine = None;
            staged.superseded_by = None;
            staged.supersedes.clear();
            staged.revision = 1;
            staged.created_at = now_rfc3339();
            staged.updated_at = staged.created_at.clone();
            staged.validation.validated_at = None;
            staged.validation.compilation = None;
            staged.validation.tests = None;
            staged.validation.security = None;
            staged.validation.architecture = None;
            staged.validation.failures =
                vec!["imported knowledge requires local revalidation".to_owned()];
            staged.fingerprint =
                artifact_fingerprint(staged.kind, &staged.title, &staged.content, &staged.scope);
            staged.id = new_id("KB", &staged.fingerprint, |_| false);
            if options.dry_run {
                report.imported.push(staged.id);
            } else {
                batch.push(staged);
                incompatible_flags.push(incompatible);
            }
        }
        if !batch.is_empty() {
            let outcomes = super::store::insert_artifacts(h, batch)?;
            for (outcome, incompatible) in outcomes.into_iter().zip(incompatible_flags) {
                match outcome {
                    super::store::InsertOutcome::Created(id) => {
                        if incompatible {
                            report.stale.push(id.clone());
                        }
                        report.imported.push(id);
                    }
                    super::store::InsertOutcome::Duplicate(id) => report.duplicates.push(id),
                }
            }
        }
        if !options.dry_run && !report.imported.is_empty() {
            record_import(h, &pack.id, path, &report.imported)?;
        }
        Ok(report)
    })
}
