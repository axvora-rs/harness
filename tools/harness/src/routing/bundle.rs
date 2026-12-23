//! Bounded, reproducible task capability bundles and progressive disclosure.
//!
//! A bundle is the *recommended and selected* resource set with its reasons,
//! provenance, revisions, gates, and budgets. Rendering is a pure function of
//! the bundle: Level 0 exposes identity only, Level 1 adds ranked candidates
//! and reasons, Level 2 adds selected activation references, and Level 3 adds
//! on-demand references. Mandatory instructions and quality gates appear at
//! every level and are never filtered by relevance.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{Provenance, ResourceId, RoutingError, pipeline::RouteReason};

/// Hard cap on one rendered bundle, in bytes.
pub const MAX_RENDER_BYTES: usize = 8_000;

/// Progressive disclosure level.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisclosureLevel {
    /// Identity and counts only.
    #[default]
    Identity,
    /// Ranked candidates with routing reasons.
    Candidates,
    /// Selected skill content references and tool schemas.
    Selected,
    /// On-demand references and supporting resources.
    OnDemand,
}

impl DisclosureLevel {
    /// Parse `0..=3`, rejecting anything else.
    pub fn parse(level: u8) -> Result<Self, RoutingError> {
        match level {
            0 => Ok(Self::Identity),
            1 => Ok(Self::Candidates),
            2 => Ok(Self::Selected),
            3 => Ok(Self::OnDemand),
            other => Err(RoutingError::InvalidRequest(format!(
                "disclosure level {other} is not in 0..=3"
            ))),
        }
    }

    /// Numeric form.
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        match self {
            Self::Identity => 0,
            Self::Candidates => 1,
            Self::Selected => 2,
            Self::OnDemand => 3,
        }
    }

    fn at_least(self, other: Self) -> bool {
        self >= other
    }
}

/// Budget envelope recorded with a bundle.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct BundleBudget {
    pub max_skills: usize,
    pub max_tools: usize,
    pub max_tokens: usize,
    pub estimated_tokens: usize,
}

impl Default for BundleBudget {
    fn default() -> Self {
        Self {
            max_skills: 8,
            max_tools: 16,
            max_tokens: MAX_RENDER_BYTES,
            estimated_tokens: 0,
        }
    }
}

/// The assembled capability bundle for one task.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TaskCapabilityBundle {
    pub goal: String,
    pub task: Option<String>,
    pub agent: Option<ResourceId>,
    pub model: Option<ResourceId>,
    /// Mandatory instructions, preserved at every disclosure level.
    pub mandatory_instructions: Vec<String>,
    /// Mandatory quality gates, preserved at every disclosure level.
    pub mandatory_gates: Vec<String>,
    pub skills: Vec<ResourceId>,
    /// Activated skill dependencies (excluding `skills` themselves).
    pub skill_dependencies: Vec<ResourceId>,
    pub mcp_servers: Vec<ResourceId>,
    pub mcp_tools: Vec<ResourceId>,
    pub context: Vec<ResourceId>,
    pub knowledge: Vec<ResourceId>,
    pub recipes: Vec<ResourceId>,
    pub workflows: Vec<ResourceId>,
    pub reasons: Vec<RouteReason>,
    /// Content revision observed at selection time, for revalidation.
    pub revisions: BTreeMap<ResourceId, String>,
    /// MCP schema digests observed at discovery, rechecked before execution.
    pub schema_revisions: BTreeMap<ResourceId, String>,
    pub provenance: BTreeMap<ResourceId, Provenance>,
    /// On-demand references (Level 3), keyed by resource.
    pub references: BTreeMap<ResourceId, String>,
    pub budget: BundleBudget,
}

impl TaskCapabilityBundle {
    /// An empty bundle for `goal`.
    #[must_use]
    pub fn new(goal: impl Into<String>) -> Self {
        Self {
            goal: goal.into(),
            ..Self::default()
        }
    }

    /// Resources whose content is activated by this bundle.
    #[must_use]
    pub fn activated(&self) -> Vec<&ResourceId> {
        self.skills
            .iter()
            .chain(&self.skill_dependencies)
            .chain(&self.mcp_tools)
            .collect()
    }

    /// Estimated activation tokens, from recorded revisions and references.
    #[must_use]
    pub fn estimate_tokens(&self) -> usize {
        let per_resource = 40usize;
        let references: usize = self
            .references
            .values()
            .map(|text| crate::context::budget::estimate_tokens(text))
            .sum();
        self.activated().len() * per_resource
            + references
            + self
                .mandatory_instructions
                .iter()
                .map(|line| line.len() / 4)
                .sum::<usize>()
            + self
                .mandatory_gates
                .iter()
                .map(|gate| gate.len() / 4)
                .sum::<usize>()
    }

    /// Enforce uniqueness, budget, and the invariant that mandatory content is
    /// present whenever the bundle carries gates or instructions.
    pub fn validate(&self) -> Result<(), RoutingError> {
        let mut seen = BTreeSet::new();
        for id in self
            .skills
            .iter()
            .chain(&self.skill_dependencies)
            .chain(&self.mcp_servers)
            .chain(&self.mcp_tools)
            .chain(&self.context)
            .chain(&self.knowledge)
            .chain(&self.recipes)
            .chain(&self.workflows)
        {
            if !seen.insert(id.clone()) {
                return Err(RoutingError::InvalidRequest(format!(
                    "{id} appears twice in the bundle"
                )));
            }
        }
        if self.skills.len() > self.budget.max_skills {
            return Err(RoutingError::BudgetExceeded {
                limit: self.budget.max_skills,
                needed: self.skills.len(),
                unit: "skills",
            });
        }
        if self.mcp_tools.len() > self.budget.max_tools {
            return Err(RoutingError::BudgetExceeded {
                limit: self.budget.max_tools,
                needed: self.mcp_tools.len(),
                unit: "tools",
            });
        }
        let estimated = self.estimate_tokens();
        if estimated > self.budget.max_tokens {
            return Err(RoutingError::BudgetExceeded {
                limit: self.budget.max_tokens,
                needed: estimated,
                unit: "tokens",
            });
        }
        if self.goal.trim().is_empty() {
            return Err(RoutingError::InvalidRequest(
                "bundle has no goal identity".to_owned(),
            ));
        }
        Ok(())
    }

    /// Render at `level`. Mandatory content is emitted at every level; later
    /// levels only append sections so the stable prefix is preserved.
    #[must_use]
    pub fn render(&self, level: DisclosureLevel) -> String {
        let mut out = String::new();
        out.push_str("# Task capability bundle\n\n");
        out.push_str(&format!("goal: {}\n", self.goal));
        if let Some(task) = &self.task {
            out.push_str(&format!("task: {task}\n"));
        }
        if let Some(agent) = &self.agent {
            out.push_str(&format!("agent: {agent}\n"));
        }
        if let Some(model) = &self.model {
            out.push_str(&format!("model: {model}\n"));
        }
        out.push_str(&format!(
            "budget: {}/{} skills, {}/{} tools, ~{}/{} tokens\n",
            self.skills.len(),
            self.budget.max_skills,
            self.mcp_tools.len(),
            self.budget.max_tools,
            self.estimate_tokens(),
            self.budget.max_tokens
        ));

        if !self.mandatory_instructions.is_empty() {
            out.push_str("\n## Mandatory instructions\n\n");
            for instruction in &self.mandatory_instructions {
                out.push_str(&format!("- {instruction}\n"));
            }
        }
        if !self.mandatory_gates.is_empty() {
            out.push_str("\n## Mandatory quality gates\n\n");
            for gate in &self.mandatory_gates {
                out.push_str(&format!("- {gate}\n"));
            }
        }

        if level.at_least(DisclosureLevel::Candidates) && !self.reasons.is_empty() {
            out.push_str("\n## Routing reasons\n\n");
            for reason in &self.reasons {
                let resource = reason
                    .resource
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_else(|| "request".to_owned());
                out.push_str(&format!(
                    "- {} [{}] {}\n",
                    resource,
                    reason.code.as_str(),
                    reason.detail
                ));
            }
        }

        if level.at_least(DisclosureLevel::Selected) {
            out.push_str("\n## Selected resources\n\n");
            for (label, ids) in [
                ("skill", &self.skills),
                ("skill_dependency", &self.skill_dependencies),
                ("mcp_server", &self.mcp_servers),
                ("mcp_tool", &self.mcp_tools),
                ("context", &self.context),
                ("knowledge", &self.knowledge),
                ("recipe", &self.recipes),
                ("workflow", &self.workflows),
            ] {
                for id in ids {
                    let revision = self
                        .revisions
                        .get(id)
                        .map(String::as_str)
                        .unwrap_or("unversioned");
                    let schema = self
                        .schema_revisions
                        .get(id)
                        .map(|digest| format!(" schema:{digest}"))
                        .unwrap_or_default();
                    out.push_str(&format!("- {label} {id} @{revision}{schema}\n"));
                }
            }
        }

        if level.at_least(DisclosureLevel::OnDemand) && !self.references.is_empty() {
            out.push_str("\n## On-demand references\n\n");
            for (id, reference) in &self.references {
                out.push_str(&format!("- {id}: {reference}\n"));
            }
        }

        truncate_bytes(&out, MAX_RENDER_BYTES)
    }
}

fn truncate_bytes(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let mut end = limit.saturating_sub(3);
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &text[..end])
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::{DisclosureLevel, TaskCapabilityBundle};
    use crate::routing::pipeline::{ReasonCode, RouteReason};
    fn sample() -> TaskCapabilityBundle {
        let mut bundle = TaskCapabilityBundle::new("ship tenancy audit");
        bundle.task = Some("T-1".to_owned());
        bundle
            .mandatory_instructions
            .push("never weaken a gate".to_owned());
        bundle.mandatory_gates.push("cargo test".to_owned());
        bundle.skills.push("skill:tenancy".parse().expect("id"));
        bundle
            .revisions
            .insert("skill:tenancy".parse().expect("id"), "r1".to_owned());
        bundle.reasons.push(RouteReason {
            code: ReasonCode::ExplicitMatch,
            resource: Some("skill:tenancy".parse().expect("id")),
            detail: "explicitly requested".to_owned(),
        });
        bundle
    }

    #[test]
    fn mandatory_content_survives_every_level() {
        for level in 0..=3 {
            let rendered = sample().render(DisclosureLevel::parse(level).expect("level"));
            assert!(rendered.contains("never weaken a gate"));
            assert!(rendered.contains("cargo test"));
        }
    }

    #[test]
    fn disclosure_is_prefix_stable() {
        let bundle = sample();
        let zero = bundle.render(DisclosureLevel::Identity);
        let one = bundle.render(DisclosureLevel::Candidates);
        let two = bundle.render(DisclosureLevel::Selected);
        assert!(one.starts_with(&zero));
        assert!(two.starts_with(&one));
        assert!(!zero.contains("## Selected resources"));
    }

    #[test]
    fn validation_rejects_duplicates_and_budget_overflow() {
        let mut bundle = sample();
        bundle
            .skill_dependencies
            .push("skill:tenancy".parse().expect("id"));
        assert!(bundle.validate().is_err());

        let mut bundle = sample();
        bundle.budget.max_skills = 0;
        assert!(bundle.validate().is_err());
    }
}
