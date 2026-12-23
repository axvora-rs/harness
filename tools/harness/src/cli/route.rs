//! `route` command: resolve a bounded task capability bundle without
//! executing anything.
//!
//! This is the runtime integration point for the routing layer: the bundle it
//! prints is exactly the resource set a caller would expose to an agent, with
//! authorization, revisions, reasons, and mandatory gates attached. It never
//! connects to an MCP server, loads a SKILL.md body, or invokes a model.

use std::path::PathBuf;

use clap::Subcommand;
use serde::Deserialize;

use super::{Harness, HarnessError, Result, print_json};
use crate::context::{SkillCatalog, load_config};
use crate::routing::{
    AllowList, DisclosureLevel, FederatedCatalog, MandatoryPolicy, McpInventory, McpServerRecord,
    ResourceDescriptor, ResourceId, RouteCache, RouteRequest, Router, Scope, StaticSource,
};

/// Routing subcommands.
#[derive(Subcommand, Debug)]
pub enum RouteCommand {
    /// Resolve and print a task capability bundle (recommendation only).
    Plan {
        /// Free-form goal text.
        goal: Option<String>,
        /// Requirement id supplying the goal, capabilities, gates, and version.
        #[arg(long)]
        requirement: Option<String>,
        /// Explicit resource id, repeatable (mandatory when given).
        #[arg(long = "id")]
        explicit: Vec<String>,
        /// Authorization grant `kind:name` or `kind:*`, repeatable.
        /// Nothing is authorized when this is empty.
        #[arg(long = "allow")]
        allow: Vec<String>,
        /// AXVORA version for version-scoped skills.
        #[arg(long)]
        version: Option<String>,
        /// Progressive disclosure level 0..=3.
        #[arg(long, default_value_t = 2)]
        level: u8,
        #[arg(long, default_value_t = 5)]
        max_skills: usize,
        #[arg(long, default_value_t = 8)]
        max_tools: usize,
        #[arg(long, default_value_t = 4_000)]
        token_budget: usize,
        /// MCP inventory JSON (`{"servers": [...]}`) already listed by the
        /// existing MCP infrastructure.
        #[arg(long)]
        mcp_inventory: Option<PathBuf>,
        /// MCP tool discovery query (defaults to the goal text).
        #[arg(long)]
        mcp_query: Option<String>,
    },
}

#[derive(Deserialize)]
struct McpInventoryFile {
    #[serde(default)]
    servers: Vec<McpServerRecord>,
}

pub(super) fn route_command(h: &Harness, command: RouteCommand, json: bool) -> Result<()> {
    match command {
        RouteCommand::Plan {
            goal,
            requirement,
            explicit,
            allow,
            version,
            level,
            max_skills,
            max_tools,
            token_budget,
            mcp_inventory,
            mcp_query,
        } => plan(
            h,
            PlanArgs {
                goal,
                requirement,
                explicit,
                allow,
                version,
                level,
                max_skills,
                max_tools,
                token_budget,
                mcp_inventory,
                mcp_query,
            },
            json,
        ),
    }
}

struct PlanArgs {
    goal: Option<String>,
    requirement: Option<String>,
    explicit: Vec<String>,
    allow: Vec<String>,
    version: Option<String>,
    level: u8,
    max_skills: usize,
    max_tools: usize,
    token_budget: usize,
    mcp_inventory: Option<PathBuf>,
    mcp_query: Option<String>,
}

fn plan(h: &Harness, args: PlanArgs, json: bool) -> Result<()> {
    let cfg = load_config(h.root())?;
    let requirements = h.requirements()?;
    let requirement = match args.requirement.as_deref() {
        Some(id) => Some(
            requirements
                .by_id(id)
                .ok_or_else(|| HarnessError::Usage(format!("unknown requirement {id}")))?,
        ),
        None => None,
    };
    let goal = args
        .goal
        .clone()
        .or_else(|| {
            requirement.map(|requirement| {
                if requirement.description.is_empty() {
                    requirement.title.clone()
                } else {
                    format!("{} {}", requirement.title, requirement.description)
                }
            })
        })
        .ok_or_else(|| {
            HarnessError::Usage("route plan needs a goal or --requirement".to_owned())
        })?;

    let version = match args
        .version
        .as_deref()
        .or(cfg.engine.axvora_version.as_deref())
    {
        Some(raw) => Some(super::parse_version(raw)?),
        None => None,
    };

    let lock = h.skills()?;
    let skill_catalog = SkillCatalog::load(h.root(), &cfg.skills)?;
    let skills = crate::routing::records_from_lock(&skill_catalog, &lock, Scope::Project)?;

    let mut catalog = FederatedCatalog::new();
    let descriptors: Vec<ResourceDescriptor> = skills
        .iter()
        .map(|skill| skill.descriptor.clone())
        .collect();
    catalog.register(&StaticSource::new("skills", descriptors))?;

    let mut inventory = McpInventory::new();
    if let Some(path) = &args.mcp_inventory {
        let text = std::fs::read_to_string(path)?;
        let file: McpInventoryFile = serde_json::from_str(&text)?;
        for server in file.servers {
            inventory.upsert_server(server)?;
        }
    }
    crate::routing::register_inventory(&mut catalog, &inventory)?;

    let mut authorization = AllowList::new();
    for pattern in &args.allow {
        authorization = authorization.allow(pattern);
    }

    let mut request = RouteRequest::new(goal);
    request.task = requirement.map(|requirement| requirement.id.clone());
    request.version = version;
    request.max_skills = args.max_skills;
    request.max_tools = args.max_tools;
    request.token_budget = args.token_budget;
    request.mcp_query = args.mcp_query;
    request.available_tools = inventory
        .tools()
        .map(|tool| format!("{}/{}", tool.server, tool.tool))
        .collect();
    for raw in &args.explicit {
        request.explicit.push(raw.parse::<ResourceId>()?);
    }
    if let Some(requirement) = requirement {
        request.required_capabilities = requirement.capabilities.iter().cloned().collect();
    }

    let mandatory = MandatoryPolicy {
        instructions: vec![
            "Mandatory instructions and quality gates are never removed by ranking.".to_owned(),
            "Routing never widens permissions, approves knowledge, or bypasses budgets.".to_owned(),
        ],
        gates: requirement
            .map(|requirement| requirement.gates.clone())
            .unwrap_or_default(),
    };
    let mut cache = RouteCache::with_capacity(8);
    let mut router = Router::new(&catalog, &authorization)
        .with_skills(&skills)
        .with_inventory(&inventory)
        .with_mandatory(&mandatory)
        .with_cache(&mut cache);
    let outcome = router.resolve(&request)?;

    if json {
        print_json(&outcome)
    } else {
        print!(
            "{}",
            outcome.bundle.render(DisclosureLevel::parse(args.level)?)
        );
        Ok(())
    }
}
