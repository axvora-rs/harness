//! Deterministic, dependency-ordered implementation planning.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Serialize;

use crate::capability::{CapabilityCatalog, Version};
use crate::context::{self, SkillCatalog, estimate_tokens};
use crate::error::{HarnessError, Result};
use crate::model::{Priority, SCHEMA};
use crate::store::now_rfc3339;

use super::BusinessSpec;

/// One execution wave of independent requirements.
#[derive(Clone, Debug, Serialize)]
pub struct PlanStage {
    pub index: usize,
    pub requirements: Vec<String>,
}

/// One requirement prepared for an implementing agent.
#[derive(Clone, Debug, Serialize)]
pub struct PlannedRequirement {
    pub id: String,
    pub task_id: String,
    pub title: String,
    pub priority: String,
    pub stage: usize,
    pub dependencies: Vec<String>,
    pub tags: Vec<String>,
    pub capabilities: Vec<String>,
    pub gates: Vec<String>,
    pub skills: Vec<String>,
    pub estimated_context_tokens: usize,
}

/// Aggregate plan statistics.
#[derive(Clone, Debug, Serialize)]
pub struct PlanSummary {
    pub requirements: usize,
    pub stages: usize,
    pub by_priority: BTreeMap<String, usize>,
    pub capabilities: Vec<String>,
    pub estimated_context_tokens: usize,
}

/// A complete implementation plan for one specification.
#[derive(Clone, Debug, Serialize)]
pub struct SpecPlan {
    pub schema: u32,
    pub generated_at: String,
    pub source: String,
    pub title: String,
    pub axvora_version: Option<String>,
    pub stages: Vec<PlanStage>,
    pub requirements: Vec<PlannedRequirement>,
    pub summary: PlanSummary,
}

/// Build an ordered plan. `version` scopes inferred capabilities when given.
pub fn build_plan(
    spec: &BusinessSpec,
    root: &Path,
    catalog: Option<&CapabilityCatalog>,
    version: Option<Version>,
) -> Result<SpecPlan> {
    if let (Some(catalog), Some(version)) = (catalog, version) {
        let mut unavailable: Vec<String> = Vec::new();
        for capability in spec.capability_refs() {
            let available = catalog
                .get(&capability)
                .is_some_and(|entry| entry.available_at(version));
            if !available {
                unavailable.push(capability);
            }
        }
        if !unavailable.is_empty() {
            return Err(HarnessError::Config(format!(
                "capabilities unavailable at AXVORA {version}: {}",
                unavailable.join(", ")
            )));
        }
    }

    let stages = stage_ids(spec)?;
    let mut stage_of: BTreeMap<&str, usize> = BTreeMap::new();
    for stage in &stages {
        for id in &stage.requirements {
            stage_of.insert(id.as_str(), stage.index);
        }
    }

    let context_config = context::load_config(root)?;
    let skills = SkillCatalog::load(root, &context_config.skills)?;

    let mut planned = Vec::new();
    let mut by_priority: BTreeMap<String, usize> = BTreeMap::new();
    let mut capabilities: BTreeSet<String> = BTreeSet::new();
    let mut total_tokens = 0usize;

    for requirement in &spec.requirements {
        let routed: Vec<String> = skills
            .route_for_task(
                &requirement.to_requirement(),
                &requirement.capabilities,
                version,
                context_config.skills.max_active_skills,
            )
            .into_iter()
            .map(|skill| skill.id.clone())
            .collect();

        let mut resolved: BTreeSet<String> = requirement.capabilities.iter().cloned().collect();
        if let Some(catalog) = catalog {
            for capability in catalog.all() {
                let version_ok = version.is_none_or(|version| capability.available_at(version));
                let tag_ok = requirement
                    .tags
                    .iter()
                    .any(|tag| capability.matches_tag(tag));
                if version_ok && tag_ok {
                    resolved.insert(capability.id.clone());
                }
            }
        }
        let resolved: Vec<String> = resolved.into_iter().collect();
        capabilities.extend(resolved.iter().cloned());

        let estimated_context_tokens = estimate_tokens(&requirement_context(requirement));
        total_tokens += estimated_context_tokens;
        *by_priority
            .entry(requirement.priority.as_str().to_owned())
            .or_insert(0) += 1;

        planned.push(PlannedRequirement {
            id: requirement.id.clone(),
            task_id: crate::tasks::task_id(&requirement.id),
            title: requirement.title.clone(),
            priority: requirement.priority.as_str().to_owned(),
            stage: stage_of.get(requirement.id.as_str()).copied().unwrap_or(0),
            dependencies: requirement.dependencies.clone(),
            tags: requirement.tags.clone(),
            capabilities: resolved,
            gates: requirement.gates.clone(),
            skills: routed,
            estimated_context_tokens,
        });
    }

    Ok(SpecPlan {
        schema: SCHEMA,
        generated_at: now_rfc3339(),
        source: spec.source.clone(),
        title: spec.title.clone(),
        axvora_version: version.map(|version| version.to_string()),
        summary: PlanSummary {
            requirements: planned.len(),
            stages: stages.len(),
            by_priority,
            capabilities: capabilities.into_iter().collect(),
            estimated_context_tokens: total_tokens,
        },
        stages,
        requirements: planned,
    })
}

fn requirement_context(requirement: &super::SpecRequirement) -> String {
    let mut text = String::new();
    text.push_str(&requirement.title);
    text.push(' ');
    text.push_str(&requirement.description);
    text.push('\n');
    for criterion in &requirement.acceptance {
        text.push_str(criterion);
        text.push('\n');
    }
    text.push_str(&requirement.implementation.join(" "));
    text.push(' ');
    text.push_str(&requirement.tags.join(" "));
    text
}

/// Group requirements into dependency-ordered waves.
fn stage_ids(spec: &BusinessSpec) -> Result<Vec<PlanStage>> {
    let index: BTreeMap<&str, usize> = spec
        .requirements
        .iter()
        .enumerate()
        .map(|(position, requirement)| (requirement.id.as_str(), position))
        .collect();
    let priority: BTreeMap<&str, Priority> = spec
        .requirements
        .iter()
        .map(|requirement| (requirement.id.as_str(), requirement.priority))
        .collect();

    let mut remaining: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for requirement in &spec.requirements {
        remaining.insert(requirement.id.clone(), requirement.dependencies.clone());
    }

    let mut done: BTreeSet<String> = BTreeSet::new();
    let mut stages = Vec::new();
    while !remaining.is_empty() {
        let mut ready: Vec<String> = remaining
            .iter()
            .filter(|(_id, dependencies)| {
                dependencies.iter().all(|dependency| {
                    if !index.contains_key(dependency.as_str()) {
                        return false;
                    }
                    done.contains(dependency)
                })
            })
            .map(|(id, _)| id.clone())
            .collect();
        if ready.is_empty() {
            let cycle = crate::graph::detect_cycle(&remaining)
                .map(|cycle| cycle.join(" -> "))
                .unwrap_or_else(|| "unknown cycle".to_owned());
            return Err(HarnessError::Config(format!(
                "requirement dependency cycle: {cycle}"
            )));
        }
        ready.sort_by_key(|id| {
            (
                priority.get(id.as_str()).copied().unwrap_or(Priority::P1),
                index.get(id.as_str()).copied().unwrap_or(usize::MAX),
                id.clone(),
            )
        });
        for id in &ready {
            done.insert(id.clone());
            remaining.remove(id);
        }
        stages.push(PlanStage {
            index: stages.len(),
            requirements: ready,
        });
    }
    Ok(stages)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::stage_ids;
    use crate::spec::parse;

    #[test]
    fn dependencies_form_stages() {
        let spec = parse(
            "# T\n\n## Goal\n\nG.\n\n## Requirement A: A\n\nTags: x\nGates: g\nImplementation: a.rs\n\n### Acceptance\n\n- ok\n\n## Requirement B: B\n\nDepends on: A\nTags: x\nGates: g\nImplementation: b.rs\n\n### Acceptance\n\n- ok\n\n## Requirement C: C\n\nTags: x\nGates: g\nImplementation: c.rs\n\n### Acceptance\n\n- ok\n",
            "s.md",
        )
        .expect("valid");
        let stages = stage_ids(&spec).expect("stages");
        assert_eq!(stages.len(), 2);
        assert_eq!(stages[0].requirements, ["A", "C"]);
        assert_eq!(stages[1].requirements, ["B"]);
    }

    #[test]
    fn cycles_are_rejected() {
        let spec = parse(
            "# T\n\n## Goal\n\nG.\n\n## Requirement A: A\n\nDepends on: B\n\n## Requirement B: B\n\nDepends on: A\n",
            "s.md",
        )
        .expect("valid");
        assert!(stage_ids(&spec).is_err());
    }

    #[test]
    fn capability_unavailable_at_requested_version_is_rejected() {
        let spec = parse(
            "# T\n\n## Goal\n\nG.\n\n## Requirement A: A\n\nCapabilities: future\nTags: x\nGates: g\nImplementation: a.rs\n\n### Acceptance\n\n- ok\n",
            "s.md",
        )
        .expect("valid");
        let file: crate::capability::CapabilitiesFile = toml::from_str(
            "[[capabilities]]\nid = \"future\"\ntitle = \"Future\"\nsince = \"0.2.0\"\ntags = [\"x\"]\ncrates = [\"axvora-core\"]\n",
        )
        .expect("catalog");
        let catalog = crate::capability::CapabilityCatalog::new(file);
        let version = crate::capability::Version::parse("0.1.0").expect("version");
        let result = super::build_plan(
            &spec,
            &std::env::temp_dir().join("axvora-spec-plan-test-nonexistent"),
            Some(&catalog),
            Some(version),
        );
        assert!(result.is_err());
    }
}
