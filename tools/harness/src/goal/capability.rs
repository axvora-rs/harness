//! Goal-scoped adaptive capability routing.
//!
//! One routing pass resolves the authoritative requirements of the ready task
//! into a bounded [`TaskCapabilityBundle`] and translates that bundle into the
//! task-scoped runtime surface. It reuses the existing routing pipeline,
//! federated catalog, skill inventory, MCP inventory, authorization policy,
//! and OpenCode selection contract; it is not a second router or orchestrator.
//!
//! Fail-closed rules:
//!
//! - A configured inventory that cannot be read or parsed is an error.
//! - An unauthorized or unsatisfiable required capability is an error.
//! - A routed resource without a concrete runtime definition is an error.
//! - An intentionally empty selection is valid and yields an empty scope.
//! - No error is ever replaced by an empty default scope.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use serde::Deserialize;

use crate::capability::Version;
use crate::context::{SkillCatalog, load_config_file};
use crate::error::{HarnessError, Result};
use crate::model::{Goal, RequirementsFile, RoutingEvidence, SkillLock, Task};
use crate::opencode::{McpServerEntry, ScopeSources, TaskScope, scope_from_route};
use crate::routing::{
    AllowList, ApprovalState, FederatedCatalog, MandatoryPolicy, McpInventory, McpServerRecord,
    RouteRequest, Router, Scope, StaticSource, records_from_lock, register_inventory,
};
use crate::store::Harness;

const MAX_SKILLS: usize = 5;
const TOKEN_BUDGET: usize = 4_000;

/// One routed task capability selection.
pub struct CapabilityRoute {
    /// Bounded runtime surface translated from the bundle.
    pub scope: TaskScope,
    /// Persisted, bounded routing provenance.
    pub evidence: RoutingEvidence,
    /// Selected skill names in activation order.
    pub skill_names: Vec<String>,
}

/// Route the ready task of `goal` and assemble its runtime scope.
pub fn route(
    h: &Harness,
    lock: &SkillLock,
    requirements: &RequirementsFile,
    goal: &Goal,
    task: Option<&Task>,
) -> Result<CapabilityRoute> {
    let cfg = load_config_file(h.root())?;
    let in_scope = task
        .map(|task| vec![task.requirement.clone()])
        .unwrap_or_else(|| goal.requirements.clone());
    let mut tags: BTreeSet<&str> = BTreeSet::new();
    let capability_owned: Vec<String> = in_scope
        .iter()
        .filter_map(|id| requirements.by_id(id))
        .flat_map(|requirement| requirement.capabilities())
        .collect();
    let capabilities: BTreeSet<&str> = capability_owned.iter().map(String::as_str).collect();
    for requirement in in_scope.iter().filter_map(|id| requirements.by_id(id)) {
        tags.extend(requirement.tags.iter().map(String::as_str));
    }

    let skill_catalog = SkillCatalog::load(h.root(), &cfg.skills)?;
    let records = records_from_lock(&skill_catalog, lock, Scope::Project)?;
    let (inventory, server_entries) = load_mcp_inventory(h)?;

    let mut federated = FederatedCatalog::new();
    federated.register(&StaticSource::new(
        "skill-lock",
        records
            .iter()
            .map(|record| record.descriptor.clone())
            .collect(),
    ))?;
    register_inventory(&mut federated, &inventory)?;

    // Reviewed skills and explicitly configured MCP resources are the only
    // authorization source. Everything else stays denied.
    let mut allow = AllowList::new();
    for entry in &lock.skills {
        allow = allow.allow(&format!("skill:{}", entry.name));
    }
    for pattern in &h.config_file.goals.mcp_allow {
        allow = allow.allow(pattern);
    }

    let routed_names = routed_skill_names(lock, &tags);
    let mut request = route_request(
        goal,
        task,
        &capabilities,
        &cfg,
        h.config_file.goals.max_mcp_tools,
        &inventory,
    );
    request.explicit = records
        .iter()
        .filter(|record| routed_names.contains(&record.descriptor.id.name().to_owned()))
        .filter(|record| record.approval == ApprovalState::Approved)
        .filter(|record| !record.version_bound_invalid)
        .map(|record| record.descriptor.id.clone())
        .collect();

    let mandatory = MandatoryPolicy {
        instructions: vec![
            "Mandatory instructions and quality gates are never removed by ranking.".to_owned(),
            "Routing never widens permissions, approves knowledge, or bypasses budgets.".to_owned(),
        ],
        gates: in_scope
            .iter()
            .filter_map(|id| requirements.by_id(id))
            .flat_map(|requirement| requirement.gates.clone())
            .collect(),
    };

    let outcome = Router::new(&federated, &allow)
        .with_skills(&records)
        .with_inventory(&inventory)
        .with_mandatory(&mandatory)
        .resolve(&request)?;

    let mut sources = ScopeSources::new(h.root());
    for record in &records {
        sources = sources.with_skill(record.clone());
    }
    for (name, entry) in server_entries {
        sources = sources.with_mcp_server(name, entry);
    }
    let scope = scope_from_route(&outcome, &sources).map_err(|error| {
        HarnessError::Config(format!(
            "routed task capabilities cannot be enforced by the runtime: {error}"
        ))
    })?;

    let mut skill_names: Vec<String> = Vec::new();
    for id in outcome
        .bundle
        .skills
        .iter()
        .chain(&outcome.bundle.skill_dependencies)
    {
        let name = id.name().to_owned();
        if !skill_names.contains(&name) {
            skill_names.push(name);
        }
    }
    skill_names.truncate(MAX_SKILLS.min(cfg.skills.max_active_skills.max(1)));

    let evidence = RoutingEvidence {
        schema: 1,
        stage: outcome.stage.as_str().to_owned(),
        catalog_revision: federated.fingerprint(),
        policy_revision: allow.fingerprint(),
        short_circuited: outcome.short_circuited,
        selected: outcome
            .selected
            .iter()
            .map(ToString::to_string)
            .take(32)
            .collect(),
        rejected: outcome
            .rejected
            .iter()
            .filter_map(|reason| reason.resource.as_ref())
            .map(ToString::to_string)
            .take(32)
            .collect(),
        reasons: outcome
            .reasons
            .iter()
            .take(32)
            .map(|reason| {
                let detail: String = reason.detail.chars().take(200).collect();
                format!("{}: {detail}", reason.code.as_str())
            })
            .collect(),
        budget_tokens: outcome.bundle.budget.max_tokens,
        estimated_tokens: outcome.bundle.budget.estimated_tokens,
    };

    Ok(CapabilityRoute {
        scope,
        evidence,
        skill_names,
    })
}

fn routed_skill_names(lock: &SkillLock, tags: &BTreeSet<&str>) -> Vec<String> {
    let mut names = Vec::new();
    for route in &lock.routes {
        if tags.contains(route.tag.as_str()) {
            for skill in &route.skills {
                if !names.contains(skill) {
                    names.push(skill.clone());
                }
            }
        }
    }
    names
}

fn route_request(
    goal: &Goal,
    task: Option<&Task>,
    capabilities: &BTreeSet<&str>,
    cfg: &crate::context::ContextConfigFile,
    max_tools: usize,
    inventory: &McpInventory,
) -> RouteRequest {
    let mut request = RouteRequest::new(format!("{} {}", goal.title, goal.objective));
    if let Some(task) = task {
        request.task = Some(format!("{} {}", task.title, task.requirement));
    }
    request.query = Some(format!(
        "{} {} {} {}",
        goal.title,
        goal.objective,
        task.map(|task| format!("{} {}", task.title, task.requirement))
            .unwrap_or_default(),
        capabilities.iter().copied().collect::<Vec<_>>().join(" ")
    ));
    request.mcp_query = request.query.clone();
    request.version = cfg.axvora_version().and_then(Version::parse);
    request.max_skills = MAX_SKILLS.min(cfg.skills.max_active_skills.max(1));
    request.max_tools = max_tools;
    request.token_budget = TOKEN_BUDGET;
    request.available_tools = inventory
        .tools()
        .map(|tool| format!("{}/{}", tool.server, tool.tool))
        .collect();
    request.required_capabilities = capabilities
        .iter()
        .map(|value| (*value).to_owned())
        .collect();
    // Decision inference stays disabled: this is the deterministic request.
    request
}

/// One server definition as written by the existing MCP infrastructure.
#[derive(Deserialize)]
struct McpServerDefinition {
    #[serde(flatten)]
    record: McpServerRecord,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    command: Vec<String>,
}

#[derive(Deserialize)]
struct McpInventoryDocument {
    #[serde(default)]
    servers: Vec<McpServerDefinition>,
}

fn inventory_path(h: &Harness) -> Option<PathBuf> {
    match &h.config_file.goals.mcp_inventory {
        Some(path) => Some(h.root().join(path)),
        None => {
            let default = h.root().join(".harness/mcp-inventory.json");
            default.is_file().then_some(default)
        }
    }
}

fn load_mcp_inventory(h: &Harness) -> Result<(McpInventory, BTreeMap<String, McpServerEntry>)> {
    let mut inventory = McpInventory::new();
    let mut entries = BTreeMap::new();
    let Some(path) = inventory_path(h) else {
        return Ok((inventory, entries));
    };
    let text = std::fs::read_to_string(&path).map_err(|error| {
        HarnessError::Config(format!(
            "MCP inventory {} is not readable: {error}",
            path.display()
        ))
    })?;
    let document: McpInventoryDocument = serde_json::from_str(&text).map_err(|error| {
        HarnessError::Config(format!(
            "MCP inventory {} is invalid: {error}",
            path.display()
        ))
    })?;
    for server in document.servers {
        let name = server.record.name.clone();
        inventory.upsert_server(server.record)?;
        let entry = match (server.url, server.command) {
            (Some(url), _) if !url.trim().is_empty() => Some(McpServerEntry::Remote { url }),
            (_, command) if !command.is_empty() => {
                Some(McpServerEntry::Local { command, cwd: None })
            }
            _ => None,
        };
        if let Some(entry) = entry {
            entries.insert(name, entry);
        }
    }
    Ok((inventory, entries))
}
