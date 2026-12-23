//! Bounded task-scoped capability configuration for one OpenCode run.
//!
//! A [`TaskScope`] is the *only* capability surface a scoped run may expose.
//! It is assembled from the existing routing inventories (see
//! [`super::selection`]) and rendered into the OpenCode configuration document
//! written by [`super::environment`]. Nothing here is a registry or a second
//! runtime: the type carries selections, validates their bounds, and renders
//! them with the documented OpenCode configuration keys.
//!
//! Rendering is not proof of runtime exposure. [`TaskScope::exposure`] reports
//! what the generated document contains and marks it verified only when a real
//! runtime confirmed it; offline tests exercise the generation and the process
//! environment, not OpenCode's own loading.

use std::collections::BTreeSet;

use super::error::OpenCodeError;
mod render;
mod types;

pub(crate) use render::ProviderSelection;
pub use types::{
    MAX_INSTRUCTIONS, MAX_MCP_SERVERS, MAX_NATIVE_TOOLS, MAX_PLUGINS, MAX_SKILLS, MAX_STEPS,
    McpServerEntry, ProviderEntry, ScopeExposure, SkillExposure, TaskInstruction,
};
use types::{ScopeFields, valid_segment};

/// The bounded capability selection for one task-scoped run.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TaskScope {
    fields: ScopeFields,
}

impl TaskScope {
    /// An empty scope: no skills, MCP servers, plugins, or native tools.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Select the agent profile the run uses.
    #[must_use]
    pub fn with_agent(mut self, agent: impl Into<String>) -> Self {
        self.fields.agent = Some(agent.into());
        self
    }

    /// Expose one instruction file.
    #[must_use]
    pub fn with_instruction_path(mut self, path: impl Into<std::path::PathBuf>) -> Self {
        self.fields
            .instructions
            .push(TaskInstruction::Path(path.into()));
        self
    }

    /// Expose mandatory instruction text (written into the run directory).
    #[must_use]
    pub fn with_instruction_text(
        mut self,
        name: impl Into<String>,
        text: impl Into<String>,
    ) -> Self {
        self.fields.instructions.push(TaskInstruction::Inline {
            name: name.into(),
            text: text.into(),
        });
        self
    }

    /// Expose one selected skill directory.
    #[must_use]
    pub fn with_skill(
        mut self,
        id: impl Into<String>,
        directory: impl Into<std::path::PathBuf>,
    ) -> Self {
        self.fields.skills.push(SkillExposure {
            id: id.into(),
            directory: directory.into(),
        });
        self
    }

    /// Expose one selected MCP server.
    #[must_use]
    pub fn with_mcp_server(mut self, name: impl Into<String>, entry: McpServerEntry) -> Self {
        self.fields.mcp_servers.insert(name.into(), entry);
        self
    }

    /// Record one tool observed for an exposed server.
    #[must_use]
    pub fn with_mcp_tool(mut self, server: impl Into<String>, tool: impl Into<String>) -> Self {
        self.fields
            .mcp_tools
            .entry(server.into())
            .or_default()
            .insert(tool.into());
        self
    }

    /// Authorize one plugin target. Anything not listed stays disabled.
    #[must_use]
    pub fn with_plugin(mut self, target: impl Into<String>) -> Self {
        self.fields.plugins.push(target.into());
        self
    }

    /// Restrict native tools to exactly `tools`.
    #[must_use]
    pub fn with_native_tools(mut self, tools: impl IntoIterator<Item = String>) -> Self {
        self.fields.native_tools = Some(tools.into_iter().collect());
        self
    }

    /// Declare a provider that is not in the built-in registry.
    #[must_use]
    pub fn with_provider(mut self, provider: ProviderEntry) -> Self {
        self.fields.provider = Some(provider);
        self
    }

    /// Bound the agent's step count.
    #[must_use]
    pub fn with_max_steps(mut self, steps: u32) -> Self {
        self.fields.max_steps = Some(steps);
        self
    }

    /// The selected agent profile, if any.
    #[must_use]
    pub fn agent(&self) -> Option<&str> {
        self.fields.agent.as_deref()
    }

    /// The declared provider definition, if any.
    #[must_use]
    pub fn provider(&self) -> Option<&ProviderEntry> {
        self.fields.provider.as_ref()
    }

    pub(super) fn skills(&self) -> impl Iterator<Item = &SkillExposure> {
        self.fields.skills.iter()
    }

    pub(super) fn mcp_servers(&self) -> impl Iterator<Item = (&String, &McpServerEntry)> {
        self.fields.mcp_servers.iter()
    }

    pub(super) fn mcp_tools(
        &self,
    ) -> &std::collections::BTreeMap<String, std::collections::BTreeSet<String>> {
        &self.fields.mcp_tools
    }

    pub(super) fn plugins(&self) -> &[String] {
        &self.fields.plugins
    }

    pub(super) fn native_tools(&self) -> Option<&BTreeSet<String>> {
        self.fields.native_tools.as_ref()
    }

    pub(super) fn max_steps(&self) -> Option<u32> {
        self.fields.max_steps
    }

    /// Reject out-of-bound or unsafe selections before anything is written.
    pub fn validate(&self) -> Result<(), OpenCodeError> {
        let fields = &self.fields;
        if fields.instructions.len() > MAX_INSTRUCTIONS
            || fields.skills.len() > MAX_SKILLS
            || fields.mcp_servers.len() > MAX_MCP_SERVERS
            || fields.plugins.len() > MAX_PLUGINS
            || fields
                .native_tools
                .as_ref()
                .is_some_and(|tools| tools.len() > MAX_NATIVE_TOOLS)
            || fields
                .max_steps
                .is_some_and(|steps| steps == 0 || steps > MAX_STEPS)
            || fields
                .agent
                .as_deref()
                .is_some_and(|agent| !valid_segment(agent))
        {
            return Err(OpenCodeError::InvalidConfig);
        }
        for instruction in &fields.instructions {
            instruction.validate()?;
        }
        for skill in &fields.skills {
            if !valid_segment(&skill.id) {
                return Err(OpenCodeError::InvalidConfig);
            }
            types::validate_path(&skill.directory)?;
        }
        for (name, server) in &fields.mcp_servers {
            if !mcp_name(name)
                || fields
                    .mcp_servers
                    .keys()
                    .any(|other| other != name && other.starts_with(&format!("{name}_")))
            {
                return Err(OpenCodeError::InvalidConfig);
            }
            server.validate()?;
        }
        for (server, tools) in &fields.mcp_tools {
            if !fields.mcp_servers.contains_key(server) || tools.iter().any(|tool| !mcp_name(tool))
            {
                return Err(OpenCodeError::InvalidConfig);
            }
        }
        for plugin in &fields.plugins {
            if !crate::opencode::config::valid_argument(plugin, types::MAX_PATH_BYTES) {
                return Err(OpenCodeError::InvalidConfig);
            }
        }
        if let Some(tools) = &fields.native_tools
            && tools.iter().any(|tool| !valid_segment(tool))
        {
            return Err(OpenCodeError::InvalidConfig);
        }
        Ok(())
    }

    /// What this scope claims to expose, and what is only generated.
    #[must_use]
    pub fn exposure(&self) -> ScopeExposure {
        let mut limitations = Vec::new();
        if self
            .fields
            .mcp_tools
            .values()
            .any(|tools| !tools.is_empty())
        {
            limitations.push(
                "MCP tool restrictions rely on the client honoring generated permissions"
                    .to_owned(),
            );
        }
        if self.fields.native_tools.is_some() {
            limitations.push(
                "native tools are generated as a permission ruleset and need a runtime check"
                    .to_owned(),
            );
        }
        ScopeExposure {
            skills: self
                .fields
                .skills
                .iter()
                .map(|skill| skill.id.clone())
                .collect(),
            mcp_servers: self.fields.mcp_servers.keys().cloned().collect(),
            mcp_tools: self
                .fields
                .mcp_tools
                .iter()
                .flat_map(|(server, tools)| {
                    tools.iter().map(move |tool| format!("{server}/{tool}"))
                })
                .collect(),
            plugins: self.fields.plugins.clone(),
            native_tools: self
                .fields
                .native_tools
                .as_ref()
                .map(|tools| tools.iter().cloned().collect())
                .unwrap_or_default(),
            instructions: self.fields.instructions.len(),
            runtime_verified: false,
            limitations,
        }
    }

    /// Write inline instructions into `directory` and return every instruction
    /// reference in stable order.
    pub(super) fn materialize_instructions(
        &self,
        directory: &std::path::Path,
    ) -> Result<Vec<String>, OpenCodeError> {
        let instructions_directory = directory.join("instructions");
        let mut references = Vec::with_capacity(self.fields.instructions.len());
        for (index, instruction) in self.fields.instructions.iter().enumerate() {
            match instruction {
                TaskInstruction::Path(path) => {
                    references.push(path.to_string_lossy().into_owned());
                }
                TaskInstruction::Inline { name, text } => {
                    std::fs::create_dir_all(&instructions_directory)
                        .map_err(OpenCodeError::StateDirectory)?;
                    let file = instructions_directory.join(format!("{index}-{name}.md"));
                    std::fs::write(&file, text).map_err(OpenCodeError::StateDirectory)?;
                    references.push(file.to_string_lossy().into_owned());
                }
            }
        }
        Ok(references)
    }

    /// Render the bounded OpenCode configuration document.
    pub(super) fn render(
        &self,
        provider: &ProviderSelection<'_>,
        instructions: &[String],
    ) -> Result<String, OpenCodeError> {
        render::render(self, provider, instructions)
    }
}

fn mcp_name(name: &str) -> bool {
    valid_segment(name)
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}
