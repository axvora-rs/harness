use std::collections::BTreeSet;

use super::router::Router;
use super::types::{ReasonCode, RouteReason, RouteStage, RouteStats, reason};
use crate::routing::{
    Action, ResourceId, ResourceKind, RouteRequest, RoutingError, SkillSelectionRequest,
    TaskCapabilityBundle, mcp::search_tools, skills::resolve_skills,
};

/// Mutable routing state handed to the dependency, MCP, and validation stages.
pub(super) struct AssemblyInput<'a> {
    pub request: &'a RouteRequest,
    pub query: &'a str,
    pub selected: &'a [ResourceId],
    pub bundle: &'a mut TaskCapabilityBundle,
    pub reasons: &'a mut Vec<RouteReason>,
    pub rejected: &'a mut Vec<RouteReason>,
    pub stage: &'a mut RouteStage,
    pub stats: &'a mut RouteStats,
}

impl Router<'_> {
    /// Resolve dependencies, expose authorized MCP tools, and validate the
    /// final bundle. Returns the exposure-ordered resource ids.
    pub(super) fn assemble(
        &mut self,
        input: AssemblyInput<'_>,
    ) -> Result<Vec<ResourceId>, RoutingError> {
        let AssemblyInput {
            request,
            query,
            selected,
            bundle,
            reasons,
            rejected,
            stage,
            stats,
        } = input;
        *stage = (*stage).max(RouteStage::Dependencies);
        let skill_roots: Vec<ResourceId> = selected
            .iter()
            .filter(|id| id.kind() == Some(ResourceKind::Skill))
            .cloned()
            .collect();
        if !skill_roots.is_empty() {
            let empty = BTreeSet::new();
            let skill_request = SkillSelectionRequest {
                task: "",
                explicit: &skill_roots,
                capabilities: &empty,
                version: request.version,
                max_active: request.max_skills.max(skill_roots.len()),
                token_budget: request.token_budget,
                available_tools: &request.available_tools,
            };
            let resolution = resolve_skills(
                self.skills,
                self.catalog,
                &skill_request,
                self.authorization,
            );
            bundle.skills = resolution.selected.clone();
            for root in &skill_roots {
                if !resolution.activated.contains(root) {
                    if request.explicit.contains(root) {
                        return Err(RoutingError::InvalidRequest(format!(
                            "explicitly selected skill {root} could not be activated"
                        )));
                    }
                    rejected.push(reason(
                        ReasonCode::NoMatch,
                        Some(root.clone()),
                        "skill could not be activated",
                    ));
                }
            }
            bundle.skill_dependencies = resolution
                .activated
                .iter()
                .filter(|id| !resolution.selected.contains(id))
                .cloned()
                .collect();
            for rejection in &resolution.rejected {
                rejected.push(reason(
                    ReasonCode::Denied,
                    Some(rejection.id.clone()),
                    format!(
                        "skill rejected ({:?}): {}",
                        rejection.code, rejection.detail
                    ),
                ));
            }
            for selection in &resolution.reasons {
                reasons.push(reason(
                    ReasonCode::DependencyAdded,
                    Some(selection.id.clone()),
                    selection.detail.clone(),
                ));
            }
        }

        if let Some(inventory) = self.inventory {
            let mcp_query = request.mcp_query.as_deref().unwrap_or(query);
            let found = search_tools(inventory, mcp_query, self.authorization, request.max_tools);
            for id in found.selected {
                if self.authorization.authorize(&id, Action::Activate) {
                    if let Some(tool) = inventory.tool(&id) {
                        if let Ok(server) = ResourceId::new(ResourceKind::McpServer, &tool.server)
                            && self.authorization.authorize(&server, Action::Activate)
                            && !bundle.mcp_servers.contains(&server)
                        {
                            bundle.mcp_servers.push(server);
                        }
                        if !bundle.mcp_tools.contains(&id) {
                            bundle.mcp_tools.push(id.clone());
                            bundle
                                .schema_revisions
                                .insert(id.clone(), tool.schema_revision.clone());
                            reasons.push(reason(
                                ReasonCode::Eligible,
                                Some(id),
                                "authorized MCP tool discovered",
                            ));
                        }
                    }
                } else {
                    rejected.push(reason(
                        ReasonCode::Denied,
                        Some(id),
                        "tool activation denied by policy",
                    ));
                }
            }
        }

        for id in selected {
            match id.kind() {
                Some(ResourceKind::McpTool) => {
                    if self.authorization.authorize(id, Action::Activate)
                        && !bundle.mcp_tools.contains(id)
                    {
                        bundle.mcp_tools.push(id.clone());
                    }
                }
                Some(ResourceKind::McpServer) => {
                    if self.authorization.authorize(id, Action::Activate)
                        && !bundle.mcp_servers.contains(id)
                    {
                        bundle.mcp_servers.push(id.clone());
                    }
                }
                Some(ResourceKind::Recipe) => bundle.recipes.push(id.clone()),
                Some(ResourceKind::Workflow) => bundle.workflows.push(id.clone()),
                Some(ResourceKind::Document) => bundle.context.push(id.clone()),
                Some(ResourceKind::Knowledge) | Some(ResourceKind::Memory) => {
                    bundle.knowledge.push(id.clone());
                }
                _ => {}
            }
        }

        *stage = (*stage).max(RouteStage::Validation);
        for id in bundle
            .skills
            .iter()
            .chain(&bundle.skill_dependencies)
            .chain(&bundle.mcp_tools)
            .chain(&bundle.mcp_servers)
            .chain(&bundle.context)
            .chain(&bundle.knowledge)
            .chain(&bundle.recipes)
            .chain(&bundle.workflows)
        {
            let descriptor = self.catalog.get(id).ok_or_else(|| {
                RoutingError::InvalidId(format!("{id} disappeared from the catalog"))
            })?;
            if !self.authorization.authorize(id, Action::Activate) {
                return Err(RoutingError::Unauthorized(id.clone()));
            }
            bundle
                .revisions
                .entry(id.clone())
                .or_insert_with(|| descriptor.revision.clone());
            bundle
                .provenance
                .entry(id.clone())
                .or_insert_with(|| descriptor.provenance.clone());
        }
        for capability in &request.required_capabilities {
            let covered = bundle.activated().into_iter().any(|id| {
                self.catalog
                    .get(id)
                    .is_some_and(|d| d.capabilities.contains(capability))
            });
            if !covered {
                return Err(RoutingError::MissingCapability(capability.clone()));
            }
        }
        bundle.budget.estimated_tokens = bundle.estimate_tokens();
        bundle.validate()?;
        reasons.push(reason(
            ReasonCode::Validated,
            None,
            "selection validated against the catalog, policy, and budgets",
        ));

        *stage = (*stage).max(RouteStage::Bundle);
        stats.skills_selected = bundle.skills.len() + bundle.skill_dependencies.len();
        stats.tools_selected = bundle.mcp_tools.len();
        let mut outcome_ids: Vec<ResourceId> = bundle.activated().into_iter().cloned().collect();
        for id in bundle
            .mcp_servers
            .iter()
            .chain(&bundle.context)
            .chain(&bundle.knowledge)
            .chain(&bundle.recipes)
            .chain(&bundle.workflows)
        {
            if !outcome_ids.contains(id) {
                outcome_ids.push(id.clone());
            }
        }
        if let Some(cache) = self.cache.as_mut() {
            cache.put(
                request.fingerprint(),
                self.catalog.revision(),
                outcome_ids.clone(),
                bundle.revisions.clone(),
            );
        }
        Ok(outcome_ids)
    }
}
