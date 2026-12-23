//! Bounded capability vocabulary shared by the scope model and its renderer.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use serde_json::Value;

use super::super::config::valid_argument;
use super::super::error::OpenCodeError;
use crate::endpoint::is_loopback_http_endpoint;

/// Upper bounds for one scope. They keep the generated document small and the
/// prompt prefix reproducible.
pub const MAX_INSTRUCTIONS: usize = 32;
pub const MAX_INSTRUCTION_BYTES: usize = 64 * 1024;
pub const MAX_SKILLS: usize = 32;
pub const MAX_MCP_SERVERS: usize = 16;
pub const MAX_PLUGINS: usize = 16;
pub const MAX_NATIVE_TOOLS: usize = 64;
pub const MAX_STEPS: u32 = 1_000;
pub(super) const MAX_NAME_BYTES: usize = 128;
pub(super) const MAX_PATH_BYTES: usize = 4_096;
const MAX_COMMAND_ARGS: usize = 64;

/// One instruction source exposed to the run.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TaskInstruction {
    /// An existing file the run may read.
    Path(PathBuf),
    /// Text the adapter writes into the run configuration directory.
    Inline { name: String, text: String },
}

impl TaskInstruction {
    pub(super) fn validate(&self) -> Result<(), OpenCodeError> {
        match self {
            Self::Path(path) => validate_path(path),
            Self::Inline { name, text } => {
                if !valid_segment(name) || text.len() > MAX_INSTRUCTION_BYTES {
                    return Err(OpenCodeError::InvalidConfig);
                }
                Ok(())
            }
        }
    }
}

/// One skill exposed to the run: the routing identity plus its SKILL.md root.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SkillExposure {
    pub id: String,
    pub directory: PathBuf,
}

/// A required MCP server. Only servers selected for the task are rendered.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum McpServerEntry {
    Local {
        command: Vec<String>,
        cwd: Option<PathBuf>,
    },
    Remote {
        url: String,
    },
}

impl McpServerEntry {
    pub(super) fn validate(&self) -> Result<(), OpenCodeError> {
        match self {
            Self::Local { command, cwd } => {
                if command.is_empty()
                    || command.len() > MAX_COMMAND_ARGS
                    || command.iter().any(|argument| {
                        argument.len() > MAX_PATH_BYTES || argument.chars().any(char::is_control)
                    })
                {
                    return Err(OpenCodeError::InvalidConfig);
                }
                if let Some(cwd) = cwd {
                    validate_path(cwd)?;
                }
                Ok(())
            }
            Self::Remote { url } => {
                let bounded = url.len() <= MAX_PATH_BYTES && !url.chars().any(char::is_control);
                let secure = url.starts_with("https://")
                    || (url.starts_with("http://") && is_loopback_http_endpoint(url));
                if bounded && secure {
                    Ok(())
                } else {
                    Err(OpenCodeError::InvalidConfig)
                }
            }
        }
    }

    pub(super) fn render(&self) -> Value {
        match self {
            Self::Local { command, cwd } => {
                let mut value = serde_json::json!({
                    "type": "local",
                    "command": command,
                    "disabled": false,
                });
                if let Some(cwd) = cwd {
                    value["cwd"] = serde_json::json!(cwd.to_string_lossy());
                }
                value
            }
            Self::Remote { url } => {
                serde_json::json!({"type": "remote", "url": url, "disabled": false})
            }
        }
    }
}

/// Provider definition carried by the scope when the provider is not part of
/// OpenCode's built-in registry. It never contains credentials.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProviderEntry {
    pub name: String,
    pub base_url: Option<String>,
    pub models: BTreeSet<String>,
}

impl ProviderEntry {
    pub(super) fn validate(&self, model_id: &str) -> Result<(), OpenCodeError> {
        if !valid_argument(&self.name, MAX_NAME_BYTES)
            || self.models.is_empty()
            || !self.models.contains(model_id)
            || self.models.iter().any(|model| !valid_argument(model, 256))
            || self.base_url.as_deref().is_some_and(|url| {
                url.len() > MAX_PATH_BYTES
                    || !(url.starts_with("https://") || is_loopback_http_endpoint(url))
            })
        {
            return Err(OpenCodeError::InvalidConfig);
        }
        Ok(())
    }
}

/// Capabilities generated into the configuration document.
///
/// `runtime_verified` stays false unless a real runtime confirmed the
/// document. `limitations` records where generation is weaker than exposure,
/// for example MCP policy being server-scoped rather than tool-scoped.
#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Serialize)]
pub struct ScopeExposure {
    pub skills: Vec<String>,
    pub mcp_servers: Vec<String>,
    pub mcp_tools: Vec<String>,
    pub plugins: Vec<String>,
    pub native_tools: Vec<String>,
    pub instructions: usize,
    pub runtime_verified: bool,
    pub limitations: Vec<String>,
}

/// The raw fields a [`super::TaskScope`] bounds and validates.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct ScopeFields {
    pub agent: Option<String>,
    pub instructions: Vec<TaskInstruction>,
    pub skills: Vec<SkillExposure>,
    pub mcp_servers: BTreeMap<String, McpServerEntry>,
    pub mcp_tools: BTreeMap<String, BTreeSet<String>>,
    pub plugins: Vec<String>,
    pub native_tools: Option<BTreeSet<String>>,
    pub provider: Option<ProviderEntry>,
    pub max_steps: Option<u32>,
}

pub(super) fn validate_path(path: &std::path::Path) -> Result<(), OpenCodeError> {
    let raw = path.to_string_lossy();
    if raw.is_empty()
        || raw.len() > MAX_PATH_BYTES
        || raw.chars().any(char::is_control)
        || !path.is_absolute()
    {
        return Err(OpenCodeError::InvalidConfig);
    }
    Ok(())
}

pub(super) fn valid_segment(value: &str) -> bool {
    valid_argument(value, MAX_NAME_BYTES)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}
