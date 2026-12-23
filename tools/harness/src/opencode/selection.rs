//! Reuse the adaptive routing result as a task-scoped runtime configuration.
//!
//! The router already decided which skills, MCP servers, tools, plugins, and
//! native tools the task may use. This module only translates that bounded
//! decision into [`TaskScope`] entries; it performs no second selection and
//! reads no skill content.
//!
//! Concrete MCP server definitions and skill roots come from the caller's
//! existing inventories. A routed resource without a concrete definition is a
//! hard error: a run must never start with a capability the adapter cannot
//! configure exactly.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::routing::{ResourceKind, RouteOutcome, SkillRecord};

use super::error::OpenCodeError;
use super::scope::{McpServerEntry, TaskScope};

/// Concrete definitions for the resources the router may select.
#[derive(Clone, Debug, Default)]
pub struct ScopeSources {
    /// Project root used to resolve repository-relative skill paths.
    pub project_root: PathBuf,
    pub skills: Vec<SkillRecord>,
    pub mcp_servers: BTreeMap<String, McpServerEntry>,
}

impl ScopeSources {
    /// Empty sources rooted at `project_root`.
    #[must_use]
    pub fn new(project_root: impl Into<PathBuf>) -> Self {
        Self {
            project_root: project_root.into(),
            skills: Vec::new(),
            mcp_servers: BTreeMap::new(),
        }
    }

    /// Add one skill record from the existing context-engine inventory.
    #[must_use]
    pub fn with_skill(mut self, skill: SkillRecord) -> Self {
        self.skills.push(skill);
        self
    }

    /// Add one concrete MCP server definition keyed by server name.
    #[must_use]
    pub fn with_mcp_server(mut self, name: impl Into<String>, entry: McpServerEntry) -> Self {
        self.mcp_servers.insert(name.into(), entry);
        self
    }
}

/// Translate one validated route into a bounded, validated task scope.
pub fn scope_from_route(
    outcome: &RouteOutcome,
    sources: &ScopeSources,
) -> Result<TaskScope, OpenCodeError> {
    let bundle = &outcome.bundle;
    let mut scope = TaskScope::new();
    if let Some(agent) = &bundle.agent {
        scope = scope.with_agent(agent.name());
    }

    for id in bundle.skills.iter().chain(&bundle.skill_dependencies) {
        let record = sources
            .skills
            .iter()
            .find(|record| record.descriptor.id == *id)
            .ok_or_else(|| OpenCodeError::MissingCapabilitySource(id.to_string()))?;
        scope = scope.with_skill(id.name(), skill_root(&record.path, &sources.project_root));
    }

    for server in &bundle.mcp_servers {
        let entry = sources
            .mcp_servers
            .get(server.name())
            .cloned()
            .ok_or_else(|| OpenCodeError::MissingCapabilitySource(server.to_string()))?;
        scope = scope.with_mcp_server(server.name(), entry);
    }

    for tool in &bundle.mcp_tools {
        let (server, name) = tool
            .name()
            .split_once('/')
            .ok_or_else(|| OpenCodeError::MissingCapabilitySource(tool.to_string()))?;
        scope = scope.with_mcp_tool(server, name);
    }

    let mut plugins = Vec::new();
    let mut native_tools = std::collections::BTreeSet::new();
    for id in &outcome.selected {
        match id.kind() {
            Some(ResourceKind::Plugin) => plugins.push(id.name().to_owned()),
            Some(ResourceKind::NativeTool) => {
                native_tools.insert(id.name().to_owned());
            }
            _ => {}
        }
    }
    for plugin in plugins {
        scope = scope.with_plugin(plugin);
    }
    if !native_tools.is_empty() {
        scope = scope.with_native_tools(native_tools);
    }

    for (index, instruction) in bundle.mandatory_instructions.iter().enumerate() {
        scope = scope.with_instruction_text(format!("mandatory-{index}"), instruction.clone());
    }

    scope.validate()?;
    Ok(scope)
}

/// Resolve a recorded SKILL.md path to the skill directory.
fn skill_root(path: &str, project_root: &Path) -> PathBuf {
    let path = Path::new(path);
    let directory = if path.file_name().is_some_and(|name| name == "SKILL.md") {
        path.parent().unwrap_or(path)
    } else {
        path
    };
    if directory.is_absolute() {
        directory.to_path_buf()
    } else {
        project_root.join(directory)
    }
}

#[cfg(test)]
mod tests {
    use super::skill_root;
    use std::path::Path;

    #[test]
    fn skill_root_uses_the_manifest_parent() {
        assert_eq!(
            skill_root(".agents/skills/tenancy/SKILL.md", Path::new("/repo")),
            Path::new("/repo/.agents/skills/tenancy")
        );
        assert_eq!(
            skill_root("/abs/skills/tenancy", Path::new("/repo")),
            Path::new("/abs/skills/tenancy")
        );
    }
}
