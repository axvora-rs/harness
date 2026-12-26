//! Business specification engine.
//!
//! Turns a reviewable Markdown specification into validated AXVORA
//! requirements, an ordered implementation plan, and a merged registry
//! update. Everything is deterministic; no model is involved.

mod parse;
mod plan;
mod tasks;
mod validate;

pub use parse::{parse, parse_file};
pub use plan::{SpecPlan, build_plan};
pub use tasks::{TaskBundle, TaskBundleReport, build_task_bundles};
pub use validate::{SpecIssue, validate};

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::{HarnessError, Result};
use crate::model::{
    EvidenceLevel, Priority, Requirement, RequirementStatus, RequirementsFile, SCHEMA,
};

/// One parsed business specification.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BusinessSpec {
    pub title: String,
    #[serde(default)]
    pub goal: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub requirements: Vec<SpecRequirement>,
    /// Origin path or label used in diagnostics.
    #[serde(default)]
    pub source: String,
}

/// One requirement written in a business specification.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SpecRequirement {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub priority: Priority,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub dependencies: Vec<String>,
    #[serde(default)]
    pub acceptance: Vec<String>,
    #[serde(default)]
    pub implementation: Vec<String>,
    #[serde(default)]
    pub gates: Vec<String>,
    #[serde(default)]
    pub required_level: EvidenceLevel,
    /// One-based line of the requirement heading in the source document.
    #[serde(default)]
    pub line: usize,
}

impl SpecRequirement {
    /// Convert to the registry representation used by tasks and verification.
    pub fn to_requirement(&self) -> Requirement {
        let mut requirement = Requirement {
            id: self.id.clone(),
            title: self.title.clone(),
            description: self.description.clone(),
            priority: self.priority,
            dependencies: self.dependencies.clone(),
            acceptance: self.acceptance.clone(),
            implementation: self.implementation.clone(),
            source_dependencies: Vec::new(),
            docs: Vec::new(),
            tags: self.tags.clone(),
            capabilities: Vec::new(),
            gates: self.gates.clone(),
            required_level: self.required_level,
            limitations: Vec::new(),
            status: RequirementStatus::Active,
            baseline: None,
        };
        requirement.set_capabilities(self.capabilities.clone());
        requirement
    }
}

impl BusinessSpec {
    /// Convert every requirement into a registry document.
    pub fn to_requirements(&self) -> RequirementsFile {
        RequirementsFile {
            schema: SCHEMA,
            requirements: self
                .requirements
                .iter()
                .map(SpecRequirement::to_requirement)
                .collect(),
        }
    }

    /// Capability ids referenced by the specification or its requirements.
    pub fn capability_refs(&self) -> Vec<String> {
        let mut refs = std::collections::BTreeSet::new();
        refs.extend(self.capabilities.iter().cloned());
        for requirement in &self.requirements {
            refs.extend(requirement.capabilities.iter().cloned());
        }
        refs.into_iter().collect()
    }
}

/// Outcome of merging a specification into the registry.
#[derive(Clone, Debug, Default, Serialize)]
pub struct MergeReport {
    pub added: Vec<String>,
    pub unchanged: Vec<String>,
    pub replaced: Vec<String>,
    pub conflicts: Vec<String>,
}

impl MergeReport {
    pub fn has_conflicts(&self) -> bool {
        !self.conflicts.is_empty()
    }
}

/// Merge `incoming` requirements into `existing`.
///
/// Identical entries are left alone. A changed entry with the same id is a
/// conflict unless `force` is set, so a specification can never silently
/// weaken or rewrite an approved requirement.
pub fn merge(
    existing: &mut RequirementsFile,
    incoming: &RequirementsFile,
    force: bool,
) -> Result<MergeReport> {
    let mut report = MergeReport::default();
    let mut index: BTreeMap<String, usize> = existing
        .requirements
        .iter()
        .enumerate()
        .map(|(position, requirement)| (requirement.id.clone(), position))
        .collect();

    for requirement in &incoming.requirements {
        match index.get(&requirement.id).copied() {
            None => {
                index.insert(requirement.id.clone(), existing.requirements.len());
                existing.requirements.push(requirement.clone());
                report.added.push(requirement.id.clone());
            }
            Some(position) => {
                let current = &existing.requirements[position];
                if same_requirement(current, requirement)? {
                    report.unchanged.push(requirement.id.clone());
                } else if force {
                    existing.requirements[position] = requirement.clone();
                    report.replaced.push(requirement.id.clone());
                } else {
                    report.conflicts.push(requirement.id.clone());
                }
            }
        }
    }
    Ok(report)
}

fn same_requirement(left: &Requirement, right: &Requirement) -> Result<bool> {
    let left = serde_json::to_value(left)?;
    let right = serde_json::to_value(right)?;
    Ok(left == right)
}

/// Read, parse, and validate a specification, returning it with its issues.
pub fn load_checked(
    path: &std::path::Path,
    catalog: Option<&crate::capability::CapabilityCatalog>,
    gates: Option<&crate::model::GatesFile>,
) -> Result<(BusinessSpec, Vec<SpecIssue>)> {
    let spec = parse_file(path)?;
    let issues = validate(&spec, catalog, gates);
    Ok((spec, issues))
}

/// Convert validation issues into one fail-closed harness error.
pub fn require_valid(issues: &[SpecIssue]) -> Result<()> {
    let errors: Vec<&SpecIssue> = issues
        .iter()
        .filter(|issue| issue.severity == crate::graph::IssueSeverity::Error)
        .collect();
    if errors.is_empty() {
        return Ok(());
    }
    let detail = errors
        .iter()
        .map(|issue| issue.message.as_str())
        .collect::<Vec<_>>()
        .join("; ");
    Err(HarnessError::Config(format!(
        "specification has {} error(s): {detail}",
        errors.len()
    )))
}
