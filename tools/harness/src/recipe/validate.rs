//! Recipe validation against capabilities, gates, skills, and templates.

use std::collections::BTreeSet;
use std::path::Path;

use serde::Serialize;

use crate::capability::{CapabilityCatalog, Version};
use crate::context::SkillCatalog;
use crate::graph::IssueSeverity;
use crate::model::GatesFile;

use super::RecipeCatalog;

/// One recipe finding.
#[derive(Clone, Debug, Serialize)]
pub struct RecipeIssue {
    pub severity: IssueSeverity,
    pub code: &'static str,
    pub recipe: Option<String>,
    pub message: String,
}

impl RecipeIssue {
    fn error(code: &'static str, recipe: Option<&str>, message: impl Into<String>) -> Self {
        Self {
            severity: IssueSeverity::Error,
            code,
            recipe: recipe.map(str::to_owned),
            message: message.into(),
        }
    }

    fn warning(code: &'static str, recipe: Option<&str>, message: impl Into<String>) -> Self {
        Self {
            severity: IssueSeverity::Warning,
            code,
            recipe: recipe.map(str::to_owned),
            message: message.into(),
        }
    }
}

/// Validate every recipe in the catalog.
pub fn validate(
    root: &Path,
    catalog: &RecipeCatalog,
    capabilities: Option<&CapabilityCatalog>,
    gates: Option<&GatesFile>,
    skills: Option<&SkillCatalog>,
    version: Option<Version>,
) -> Vec<RecipeIssue> {
    let mut issues = Vec::new();
    let mut seen = BTreeSet::new();

    for recipe in catalog.all() {
        let id = recipe.id.as_str();
        if id.trim().is_empty() {
            issues.push(RecipeIssue::error(
                "recipe-id-empty",
                None,
                "recipe has an empty id",
            ));
        } else if !seen.insert(id.to_owned()) {
            issues.push(RecipeIssue::error(
                "recipe-duplicate",
                Some(id),
                format!("duplicate recipe id '{id}'"),
            ));
        }
        if recipe.title.trim().is_empty() {
            issues.push(RecipeIssue::error(
                "recipe-title-empty",
                Some(id),
                "recipe has an empty title",
            ));
        }

        let since = Version::parse(&recipe.since);
        if since.is_none() {
            issues.push(RecipeIssue::error(
                "recipe-version-invalid",
                Some(id),
                format!("invalid since version '{}'", recipe.since),
            ));
        }
        if let Some(until) = recipe.until.as_deref() {
            match (since, Version::parse(until)) {
                (Some(since), Some(until)) if until <= since => issues.push(RecipeIssue::error(
                    "recipe-window-invalid",
                    Some(id),
                    format!("until {until} must be greater than since {since}"),
                )),
                (_, None) => issues.push(RecipeIssue::error(
                    "recipe-version-invalid",
                    Some(id),
                    format!("invalid until version '{until}'"),
                )),
                _ => {}
            }
        }
        if let Some(version) = version
            && !recipe.applies_at(version)
        {
            issues.push(RecipeIssue::error(
                "recipe-unavailable",
                Some(id),
                format!("recipe is not available at AXVORA version {version}"),
            ));
        }

        if recipe.capabilities.is_empty() {
            issues.push(RecipeIssue::warning(
                "recipe-capabilities-missing",
                Some(id),
                "recipe requires no capabilities",
            ));
        }
        for capability in &recipe.capabilities {
            match capabilities {
                None => issues.push(RecipeIssue::warning(
                    "recipe-capabilities-unchecked",
                    Some(id),
                    format!("cannot verify capability '{capability}': no capability catalog"),
                )),
                Some(catalog) => match catalog.get(capability) {
                    None => issues.push(RecipeIssue::error(
                        "recipe-capability-unknown",
                        Some(id),
                        format!("references unknown capability '{capability}'"),
                    )),
                    Some(entry) => {
                        if let Some(version) = version
                            && !entry.available_at(version)
                        {
                            issues.push(RecipeIssue::error(
                                "recipe-capability-unavailable",
                                Some(id),
                                format!(
                                    "capability '{capability}' is not available at AXVORA {version}"
                                ),
                            ));
                        }
                    }
                },
            }
        }

        if recipe.gates.is_empty() {
            issues.push(RecipeIssue::warning(
                "recipe-gates-missing",
                Some(id),
                "recipe declares no quality gates",
            ));
        } else if let Some(gates) = gates
            && !gates.gates.is_empty()
        {
            for gate in &recipe.gates {
                if gates.by_id(gate).is_none() {
                    issues.push(RecipeIssue::error(
                        "recipe-gate-unknown",
                        Some(id),
                        format!("references undefined quality gate '{gate}'"),
                    ));
                }
            }
        }

        if let Some(skills) = skills
            && !skills.skills.is_empty()
        {
            for skill in &recipe.skills {
                if !skills.skills.contains_key(skill) {
                    issues.push(RecipeIssue::warning(
                        "recipe-skill-unknown",
                        Some(id),
                        format!("references skill '{skill}' not found in the skill catalog"),
                    ));
                }
            }
        }

        if recipe.acceptance.is_empty() {
            issues.push(RecipeIssue::error(
                "recipe-acceptance-missing",
                Some(id),
                "recipe declares no executable acceptance commands",
            ));
        } else if recipe
            .acceptance
            .iter()
            .any(|command| command.trim().is_empty())
        {
            issues.push(RecipeIssue::error(
                "recipe-acceptance-empty",
                Some(id),
                "recipe has an empty acceptance command",
            ));
        }

        match recipe.template_dir.as_deref() {
            None => issues.push(RecipeIssue::warning(
                "recipe-template-missing",
                Some(id),
                "recipe declares no template directory",
            )),
            Some(dir) if !root.join(dir).is_dir() => issues.push(RecipeIssue::error(
                "recipe-template-invalid",
                Some(id),
                format!("template directory '{dir}' does not exist"),
            )),
            Some(_) => {}
        }

        if recipe.architecture.is_empty() {
            issues.push(RecipeIssue::warning(
                "recipe-architecture-missing",
                Some(id),
                "recipe declares no architecture constraints",
            ));
        }
        if recipe.security.is_empty() {
            issues.push(RecipeIssue::warning(
                "recipe-security-missing",
                Some(id),
                "recipe declares no security constraints",
            ));
        }
        for key in &recipe.config {
            if key.chars().any(|character| character.is_ascii_lowercase()) {
                issues.push(RecipeIssue::warning(
                    "recipe-config-style",
                    Some(id),
                    format!("configuration key '{key}' should be UPPER_SNAKE_CASE"),
                ));
            }
            if looks_secret(key) {
                issues.push(RecipeIssue::warning(
                    "recipe-config-secret",
                    Some(id),
                    format!(
                        "configuration key '{key}' looks secret; require it at runtime, never store it"
                    ),
                ));
            }
        }
    }

    issues
}

fn looks_secret(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    ["SECRET", "TOKEN", "PASSWORD", "PRIVATE_KEY", "API_KEY"]
        .iter()
        .any(|marker| upper.contains(marker))
}
