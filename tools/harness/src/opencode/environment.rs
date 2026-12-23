//! Isolated OpenCode execution environments for local and authorized external runs.
//!
//! Both paths generate one task-scoped configuration document and run it from
//! an owner-only per-run directory. Isolation is layered, from strongest to
//! weakest, because no single variable is sufficient:
//!
//! - `OPENCODE_CONFIG_DIR` replaces OpenCode's *global* configuration
//!   directory (`packages/util/src/global.ts`).
//! - `OPENCODE_CONFIG_CONTENT` is an inline document layered above files.
//! - `OPENCODE_CONFIG_PROJECT_DISABLE` drops project configuration and project
//!   instruction discovery (`packages/cli/src/server-process.ts`).
//! - `OPENCODE_TEST_HOME` (external) or `HOME` (local) isolates the
//!   `.agents`/`.claude` compatibility roots (`packages/core/src/config/discovery.ts`).
//!
//! For an authorized external provider the caller's credential store
//! (`XDG_DATA_HOME`) and environment are preserved so authentication keeps
//! working; nothing is copied. The transcript, cache, and state directories are
//! redirected. Local runs clear the environment and isolate every XDG root.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::process::Command;

use super::config::{OpenCodeConfig, OpenCodeDataPolicy};
use super::error::OpenCodeError;
use super::scope::ProviderSelection;
use super::state::{
    STALE_RUN_RETENTION, create_run_config_directory, ensure_no_system_configuration,
    prepare_state_directories, recover_stale_run_directories, write_config_document,
};

/// Variables a local run keeps from the caller's environment.
const LOCAL_PASSTHROUGH: [&str; 7] = ["PATH", "TMPDIR", "TMP", "TEMP", "LANG", "LC_ALL", "TERM"];

/// Variables removed from an external run because they could inject or
/// redirect configuration. Everything else, including credentials, is kept.
const EXTERNAL_OVERRIDDEN: [&str; 5] = [
    "OPENCODE_CONFIG",
    "OPENCODE_CONFIG_PROJECT_DISABLE",
    "OPENCODE_DISABLE_PROJECT_CONFIG",
    "OPENCODE_TEST_HOME",
    "XDG_CACHE_HOME",
];

/// Bounded view of the caller's environment.
///
/// Taking this as an argument instead of reading the process environment makes
/// the generated environment testable without mutating global state.
#[derive(Clone, Debug, Default)]
pub struct HostEnvironment {
    vars: Vec<(OsString, OsString)>,
}

impl HostEnvironment {
    /// Read the variables the local path may pass through.
    #[must_use]
    pub fn capture() -> Self {
        let mut captured = Self::empty();
        for name in LOCAL_PASSTHROUGH {
            if let Some(value) = std::env::var_os(name) {
                captured = captured.with(name, value);
            }
        }
        #[cfg(windows)]
        for name in ["SYSTEMROOT", "WINDIR"] {
            if let Some(value) = std::env::var_os(name) {
                captured = captured.with(name, value);
            }
        }
        captured
    }

    /// An empty environment.
    #[must_use]
    pub fn empty() -> Self {
        Self::default()
    }

    /// Set one variable.
    #[must_use]
    pub fn with(mut self, name: &str, value: impl Into<OsString>) -> Self {
        let name = OsString::from(name);
        let value = value.into();
        if let Some(existing) = self.vars.iter_mut().find(|(key, _)| *key == name) {
            existing.1 = value;
        } else {
            self.vars.push((name, value));
        }
        self
    }

    fn get(&self, name: &str) -> Option<&OsStr> {
        self.vars
            .iter()
            .find(|(key, _)| key == OsStr::new(name))
            .map(|(_, value)| value.as_os_str())
    }
}

/// Configure `command` for one task-scoped run and return the run directory
/// that must be removed when the process finishes.
pub(super) fn configure_environment(
    command: &mut Command,
    config: &OpenCodeConfig,
    host: &HostEnvironment,
) -> Result<PathBuf, OpenCodeError> {
    let external = config.data_policy == Some(OpenCodeDataPolicy::ExternalAuthorized);
    if !external {
        ensure_no_system_configuration()?;
    }
    let directories = prepare_state_directories(config)?;
    recover_stale_run_directories(&directories.root, STALE_RUN_RETENTION);
    let config_directory = create_run_config_directory(&directories.root, config)?;
    match prepare_document(config, &config_directory) {
        Ok(content) => {
            if external {
                configure_external(command, &directories, &config_directory, &content);
            } else {
                configure_local(command, &directories, &config_directory, &content, host);
            }
            Ok(config_directory)
        }
        Err(error) => {
            let _ = std::fs::remove_dir_all(&config_directory);
            Err(error)
        }
    }
}

fn prepare_document(
    config: &OpenCodeConfig,
    config_directory: &std::path::Path,
) -> Result<String, OpenCodeError> {
    let mut scope = config.scope.clone().unwrap_or_default();
    if scope.agent().is_none()
        && let Some(agent) = &config.agent
    {
        scope = scope.with_agent(agent.clone());
    }

    let (provider_id, provider_name, provider_prefix, endpoint) = match config.data_policy {
        Some(OpenCodeDataPolicy::LocalOllama) => (
            "ollama",
            "Ollama",
            "ollama/".to_owned(),
            Some(config.endpoint.as_str()),
        ),
        Some(OpenCodeDataPolicy::LocalUnsloth) => (
            "unsloth",
            "Unsloth",
            "unsloth/".to_owned(),
            Some(config.endpoint.as_str()),
        ),
        Some(OpenCodeDataPolicy::ExternalAuthorized) => {
            let provider = config
                .external_provider
                .as_deref()
                .ok_or(OpenCodeError::InvalidConfig)?;
            (provider, provider, format!("{provider}/"), None)
        }
        None => return Err(OpenCodeError::InvalidConfig),
    };
    let model_id = config
        .model
        .strip_prefix(provider_prefix.as_str())
        .ok_or(OpenCodeError::InvalidConfig)?;
    let provider = ProviderSelection {
        provider_id,
        provider_name,
        model_id,
        model: &config.model,
        endpoint,
    };
    let instructions = scope.materialize_instructions(config_directory)?;
    let content = scope.render(&provider, &instructions)?;
    write_config_document(config_directory, &content)?;
    Ok(content)
}

fn configure_local(
    command: &mut Command,
    directories: &super::state::StateDirectories,
    config_directory: &std::path::Path,
    content: &str,
    host: &HostEnvironment,
) {
    command.env_clear();
    for name in LOCAL_PASSTHROUGH {
        if let Some(value) = host.get(name) {
            command.env(name, value);
        }
    }
    #[cfg(windows)]
    for name in ["SYSTEMROOT", "WINDIR"] {
        if let Some(value) = host.get(name) {
            command.env(name, value);
        }
    }
    command
        .env("HOME", &directories.home)
        .env("XDG_CONFIG_HOME", &directories.config)
        .env("XDG_DATA_HOME", &directories.data)
        .env("XDG_CACHE_HOME", &directories.cache)
        .env("XDG_STATE_HOME", &directories.state)
        .env("APPDATA", directories.config.join("appdata"))
        .env("LOCALAPPDATA", directories.data.join("local"))
        .env("USERPROFILE", &directories.home)
        .env("OPENCODE_CONFIG_CONTENT", content)
        .env("OPENCODE_CONFIG_DIR", config_directory)
        .env("OPENCODE_CONFIG_PROJECT_DISABLE", "1")
        .env("OPENCODE_DISABLE_CLAUDE_CODE", "1")
        .env("OPENCODE_DISABLE_CLAUDE_CODE_SKILLS", "1");
}

fn configure_external(
    command: &mut Command,
    directories: &super::state::StateDirectories,
    config_directory: &std::path::Path,
    content: &str,
) {
    for name in EXTERNAL_OVERRIDDEN {
        command.env_remove(name);
    }
    command
        // Isolates OpenCode's own home-based discovery while leaving the real
        // HOME available to credential helpers.
        .env("OPENCODE_TEST_HOME", &directories.home)
        .env("XDG_CACHE_HOME", &directories.cache)
        .env("XDG_STATE_HOME", &directories.state)
        .env("OPENCODE_CONFIG_CONTENT", content)
        .env("OPENCODE_CONFIG_DIR", config_directory)
        .env("OPENCODE_CONFIG_PROJECT_DISABLE", "1")
        .env("OPENCODE_DISABLE_CLAUDE_CODE", "1")
        .env("OPENCODE_DISABLE_CLAUDE_CODE_SKILLS", "1");
}
