//! Minimal, task-scoped context bundles for implementing agents.
//!
//! Each bundle answers the questions an agent would otherwise spend its
//! reasoning budget researching: what business outcome is required, which
//! acceptance criteria prove it, which AXVORA capabilities and APIs apply at
//! the target version, which skills and recipes to load, where the code lives,
//! which architecture/security constraints apply, and how the result is
//! verified.

use std::collections::BTreeSet;
use std::path::Path;

use serde::Serialize;

use crate::capability::CapabilityCatalog;
use crate::context::estimate_tokens;
use crate::error::Result;
use crate::model::{GatesFile, SCHEMA};
use crate::recipe::RecipeCatalog;
use crate::store::now_rfc3339;

use super::{BusinessSpec, build_plan};

/// Capability summary embedded in a task bundle.
#[derive(Clone, Debug, Serialize)]
pub struct BundleCapability {
    pub id: String,
    pub title: String,
    pub status: String,
    pub since: String,
    pub crates: Vec<String>,
    pub contracts: Vec<String>,
    pub docs: Vec<String>,
}

/// One implementable task with its complete context.
#[derive(Clone, Debug, Serialize)]
pub struct TaskBundle {
    pub id: String,
    pub task_id: String,
    pub title: String,
    pub priority: String,
    pub stage: usize,
    pub objective: String,
    pub domain_requirements: Vec<String>,
    pub capabilities: Vec<BundleCapability>,
    pub api_surface: Vec<String>,
    pub skills: Vec<String>,
    pub recipes: Vec<String>,
    pub source_files: Vec<String>,
    pub architecture_constraints: Vec<String>,
    pub security_constraints: Vec<String>,
    pub verification_commands: Vec<String>,
    pub estimated_context_tokens: usize,
    pub context: String,
}

/// All bundles for one specification.
#[derive(Clone, Debug, Serialize)]
pub struct TaskBundleReport {
    pub schema: u32,
    pub generated_at: String,
    pub source: String,
    pub axvora_version: Option<String>,
    pub bundles: Vec<TaskBundle>,
}

/// Build one bounded context bundle per specification requirement.
pub fn build_task_bundles(
    spec: &BusinessSpec,
    root: &Path,
    catalog: Option<&CapabilityCatalog>,
    recipes: Option<&RecipeCatalog>,
    gates: &GatesFile,
    version: Option<crate::capability::Version>,
) -> Result<TaskBundleReport> {
    let plan = build_plan(spec, root, catalog, version)?;
    let mut bundles = Vec::new();

    for planned in &plan.requirements {
        let requirement = spec
            .requirements
            .iter()
            .find(|requirement| requirement.id == planned.id)
            .ok_or_else(|| {
                crate::error::HarnessError::State(format!(
                    "plan contains unknown requirement {}",
                    planned.id
                ))
            })?;

        let mut capabilities = Vec::new();
        let mut api_surface = BTreeSet::new();
        let mut source_files: BTreeSet<String> =
            requirement.implementation.iter().cloned().collect();
        for id in &planned.capabilities {
            match catalog.and_then(|catalog| catalog.get(id)) {
                Some(entry) => {
                    api_surface.extend(entry.contracts.iter().cloned());
                    api_surface.extend(entry.symbols.iter().cloned());
                    for krate in &entry.crates {
                        source_files.insert(format!("crate:{krate}"));
                    }
                    capabilities.push(BundleCapability {
                        id: entry.id.clone(),
                        title: entry.title.clone(),
                        status: entry.status.as_str().to_owned(),
                        since: entry.since.clone(),
                        crates: entry.crates.clone(),
                        contracts: entry.contracts.clone(),
                        docs: entry.docs.clone(),
                    });
                }
                None => capabilities.push(BundleCapability {
                    id: id.clone(),
                    title: "(not in capability catalog)".to_owned(),
                    status: "unknown".to_owned(),
                    since: String::new(),
                    crates: Vec::new(),
                    contracts: Vec::new(),
                    docs: Vec::new(),
                }),
            }
        }

        let matched_recipes: Vec<_> = recipes
            .map(|catalog| catalog.for_capabilities(&planned.capabilities))
            .unwrap_or_default()
            .into_iter()
            .filter(|recipe| version.is_none_or(|version| recipe.applies_at(version)))
            .collect();
        let mut architecture_constraints = BTreeSet::new();
        architecture_constraints.insert(
            "Keep domain logic, application services, and infrastructure adapters separated."
                .to_owned(),
        );
        let mut security_constraints = BTreeSet::new();
        for recipe in &matched_recipes {
            architecture_constraints.extend(recipe.architecture.iter().cloned());
            security_constraints.extend(recipe.security.iter().cloned());
        }

        let verification_commands = planned
            .gates
            .iter()
            .filter_map(|gate| gates.by_id(gate))
            .map(|gate| gate.command.join(" "))
            .collect();

        let mut bundle = TaskBundle {
            id: requirement.id.clone(),
            task_id: planned.task_id.clone(),
            title: requirement.title.clone(),
            priority: planned.priority.clone(),
            stage: planned.stage,
            objective: objective(requirement),
            domain_requirements: requirement.acceptance.clone(),
            capabilities,
            api_surface: api_surface.into_iter().collect(),
            skills: planned.skills.clone(),
            recipes: matched_recipes
                .iter()
                .map(|recipe| recipe.id.clone())
                .collect(),
            source_files: source_files.into_iter().collect(),
            architecture_constraints: architecture_constraints.into_iter().collect(),
            security_constraints: security_constraints.into_iter().collect(),
            verification_commands,
            estimated_context_tokens: 0,
            context: String::new(),
        };
        bundle.context = render(&bundle);
        bundle.estimated_context_tokens = estimate_tokens(&bundle.context);
        bundles.push(bundle);
    }

    Ok(TaskBundleReport {
        schema: SCHEMA,
        generated_at: now_rfc3339(),
        source: spec.source.clone(),
        axvora_version: version.map(|version| version.to_string()),
        bundles,
    })
}

fn objective(requirement: &super::SpecRequirement) -> String {
    if requirement.description.trim().is_empty() {
        requirement.title.clone()
    } else {
        requirement.description.clone()
    }
}

fn render(bundle: &TaskBundle) -> String {
    let mut out = String::new();
    out.push_str(&format!("# Task {}: {}\n\n", bundle.task_id, bundle.title));
    out.push_str("## Business objective\n\n");
    out.push_str(&bundle.objective);
    out.push_str("\n\n## Domain requirements (acceptance)\n\n");
    for criterion in &bundle.domain_requirements {
        out.push_str(&format!("- [ ] {criterion}\n"));
    }
    out.push_str("\n## AXVORA capabilities in scope\n\n");
    if bundle.capabilities.is_empty() {
        out.push_str("- (none resolved)\n");
    }
    for capability in &bundle.capabilities {
        out.push_str(&format!(
            "- `{}` [{}] since {}: {}\n",
            capability.id, capability.status, capability.since, capability.title
        ));
        if !capability.crates.is_empty() {
            out.push_str(&format!("  - crates: {}\n", capability.crates.join(", ")));
        }
        if !capability.contracts.is_empty() {
            out.push_str(&format!(
                "  - contracts: {}\n",
                capability.contracts.join(", ")
            ));
        }
        if !capability.docs.is_empty() {
            out.push_str(&format!("  - docs: {}\n", capability.docs.join(", ")));
        }
    }
    if !bundle.api_surface.is_empty() {
        out.push_str("\n## Exact API surface\n\n");
        for item in &bundle.api_surface {
            out.push_str(&format!("- `{item}`\n"));
        }
    }
    out.push_str("\n## Skills and recipes\n\n");
    out.push_str(&format!(
        "- skills: {}\n",
        if bundle.skills.is_empty() {
            "(none routed)".to_owned()
        } else {
            bundle.skills.join(", ")
        }
    ));
    out.push_str(&format!(
        "- recipes: {}\n",
        if bundle.recipes.is_empty() {
            "(none matched)".to_owned()
        } else {
            bundle.recipes.join(", ")
        }
    ));
    out.push_str("\n## Relevant source files\n\n");
    for file in &bundle.source_files {
        out.push_str(&format!("- {file}\n"));
    }
    out.push_str("\n## Architecture constraints\n\n");
    for constraint in &bundle.architecture_constraints {
        out.push_str(&format!("- {constraint}\n"));
    }
    out.push_str("\n## Security constraints\n\n");
    if bundle.security_constraints.is_empty() {
        out.push_str("- (none declared by matched recipes)\n");
    }
    for constraint in &bundle.security_constraints {
        out.push_str(&format!("- {constraint}\n"));
    }
    out.push_str("\n## Verification commands\n\n```sh\n");
    for command in &bundle.verification_commands {
        out.push_str(command);
        out.push('\n');
    }
    out.push_str("```\n");
    out
}
