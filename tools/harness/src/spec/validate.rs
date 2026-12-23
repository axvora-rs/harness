//! Cross-registry validation for business specifications.

use std::collections::BTreeSet;

use serde::Serialize;

use crate::capability::CapabilityCatalog;
use crate::graph::{self, IssueSeverity};
use crate::model::GatesFile;

use super::BusinessSpec;

/// One specification finding.
#[derive(Clone, Debug, Serialize)]
pub struct SpecIssue {
    pub severity: IssueSeverity,
    pub code: &'static str,
    pub requirement: Option<String>,
    pub message: String,
}

impl SpecIssue {
    fn error(code: &'static str, requirement: Option<&str>, message: impl Into<String>) -> Self {
        Self {
            severity: IssueSeverity::Error,
            code,
            requirement: requirement.map(str::to_owned),
            message: message.into(),
        }
    }

    fn warning(code: &'static str, requirement: Option<&str>, message: impl Into<String>) -> Self {
        Self {
            severity: IssueSeverity::Warning,
            code,
            requirement: requirement.map(str::to_owned),
            message: message.into(),
        }
    }
}

/// Validate a parsed specification against itself, the capability catalog,
/// and the configured quality gates.
pub fn validate(
    spec: &BusinessSpec,
    catalog: Option<&CapabilityCatalog>,
    gates: Option<&GatesFile>,
) -> Vec<SpecIssue> {
    let mut issues = Vec::new();

    if spec.title.trim().is_empty() {
        issues.push(SpecIssue::error(
            "title-missing",
            None,
            "specification has no '# <title>' heading",
        ));
    }
    if spec.goal.trim().is_empty() {
        issues.push(SpecIssue::warning(
            "goal-missing",
            None,
            "specification has no '## Goal' section",
        ));
    }
    if spec.requirements.is_empty() {
        issues.push(SpecIssue::error(
            "requirements-empty",
            None,
            "specification defines no requirements",
        ));
        return issues;
    }

    let registry = spec.to_requirements();
    for issue in graph::validate_requirements(&registry) {
        issues.push(SpecIssue {
            severity: issue.severity,
            code: "dependency-graph",
            requirement: None,
            message: issue.message,
        });
    }

    for requirement in &spec.requirements {
        let id = Some(requirement.id.as_str());
        if requirement.acceptance.is_empty() {
            issues.push(SpecIssue::error(
                "acceptance-missing",
                id,
                format!("{} has no acceptance criteria", requirement.id),
            ));
        }
        let mut seen = BTreeSet::new();
        for criterion in &requirement.acceptance {
            if !seen.insert(criterion.trim().to_ascii_lowercase()) {
                issues.push(SpecIssue::warning(
                    "acceptance-duplicate",
                    id,
                    format!(
                        "{} repeats acceptance criterion '{criterion}'",
                        requirement.id
                    ),
                ));
            }
        }
        if requirement.implementation.is_empty() {
            issues.push(SpecIssue::warning(
                "implementation-missing",
                id,
                format!("{} names no implementation files", requirement.id),
            ));
        }
        if requirement.gates.is_empty() {
            issues.push(SpecIssue::warning(
                "gates-missing",
                id,
                format!("{} declares no quality gates", requirement.id),
            ));
        }
        if requirement.tags.is_empty() {
            issues.push(SpecIssue::warning(
                "tags-missing",
                id,
                format!(
                    "{} declares no tags; skills and capabilities cannot route",
                    requirement.id
                ),
            ));
        }

        if let Some(gates) = gates
            && !gates.gates.is_empty()
        {
            for gate in &requirement.gates {
                if gates.by_id(gate).is_none() {
                    issues.push(SpecIssue::error(
                        "gate-unknown",
                        id,
                        format!(
                            "{} references undefined quality gate '{gate}'",
                            requirement.id
                        ),
                    ));
                }
            }
        }

        if let Some(catalog) = catalog {
            for capability in &requirement.capabilities {
                if catalog.get(capability.as_str()).is_none() {
                    issues.push(SpecIssue::error(
                        "capability-unknown",
                        id,
                        format!(
                            "{} references unknown capability '{capability}'",
                            requirement.id
                        ),
                    ));
                }
            }
        }
    }

    match catalog {
        Some(catalog) => {
            if catalog.is_empty() {
                issues.push(SpecIssue::warning(
                    "capability-catalog-empty",
                    None,
                    "capability catalog is empty",
                ));
            }
            for capability in &spec.capabilities {
                if catalog.get(capability).is_none() {
                    issues.push(SpecIssue::error(
                        "capability-unknown",
                        None,
                        format!("specification references unknown capability '{capability}'"),
                    ));
                }
            }
        }
        None if !spec.capability_refs().is_empty() => issues.push(SpecIssue::warning(
            "capability-catalog-missing",
            None,
            "no .harness/capabilities.toml; capability references are not verified",
        )),
        None => {}
    }

    issues
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::validate;
    use crate::spec::parse;

    fn spec(extra: &str) -> String {
        format!(
            "# T\n\n## Goal\n\nDo it.\n\n## Requirement A: A\n\nTags: api\nGates: fmt\nImplementation: src/a.rs\n\n### Acceptance\n\n- Works.\n{extra}"
        )
    }

    #[test]
    fn reports_missing_acceptance_as_an_error() {
        let parsed = parse(
            "# T\n\n## Goal\n\nDo it.\n\n## Requirement A: A\n\nImplementation: a.rs\n",
            "s.md",
        )
        .expect("valid");
        let issues = validate(&parsed, None, None);
        assert!(issues.iter().any(|issue| issue.code == "acceptance-missing"
            && issue.severity == crate::graph::IssueSeverity::Error));
    }

    #[test]
    fn unknown_gate_is_an_error() {
        let parsed = parse(&spec(""), "s.md").expect("valid");
        let gates: crate::model::GatesFile =
            toml::from_str("[[gates]]\nid = \"ok\"\ncommand = [\"true\"]\n").expect("gates");
        let catalog = crate::capability::CapabilityCatalog::default();
        let issues = validate(&parsed, Some(&catalog), Some(&gates));
        assert!(issues.iter().any(|issue| issue.code == "gate-unknown"));
    }
}
