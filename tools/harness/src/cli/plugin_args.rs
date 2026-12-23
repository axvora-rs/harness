//! Clap argument types for plugin, hook, and MCP commands.

use std::path::PathBuf;

use clap::Subcommand;

/// MCP subcommands.
#[cfg(feature = "mcp")]
#[derive(Subcommand, Debug)]
pub enum McpCommand {
    /// Serve MCP over stdin/stdout for a coding-agent client.
    Serve,
}

/// Coding-agent client whose hook contract is emitted.
#[derive(clap::ValueEnum, Clone, Copy, Debug)]
pub enum HookClientArg {
    Opencode,
    Codex,
}

/// Client targeted by plugin installation commands.
#[derive(clap::ValueEnum, Clone, Copy, Debug)]
pub enum PluginClientArg {
    Opencode,
    Codex,
}

impl From<PluginClientArg> for crate::plugin_package::Client {
    fn from(client: PluginClientArg) -> Self {
        match client {
            PluginClientArg::Opencode => Self::Opencode,
            PluginClientArg::Codex => Self::Codex,
        }
    }
}

/// Lifecycle event forwarded by a coding-agent client.
#[derive(clap::ValueEnum, Clone, Copy, Debug)]
pub enum HookEventArg {
    #[value(name = "SessionStart", alias = "session-start")]
    SessionStart,
    #[value(name = "UserPromptSubmit", alias = "user-prompt-submit")]
    UserPromptSubmit,
    #[value(name = "PreToolUse", alias = "pre-tool-use")]
    PreToolUse,
    #[value(name = "PostToolUse", alias = "post-tool-use")]
    PostToolUse,
    #[value(name = "PreCompact", alias = "pre-compact")]
    PreCompact,
    #[value(name = "PostCompact", alias = "post-compact")]
    PostCompact,
    #[value(name = "SubagentStart", alias = "subagent-start")]
    SubagentStart,
    #[value(name = "SubagentStop", alias = "subagent-stop")]
    SubagentStop,
    #[value(name = "Stop")]
    Stop,
    #[value(name = "SessionEnd", alias = "session-end")]
    SessionEnd,
    #[value(name = "Interrupt")]
    Interrupt,
}

/// Plugin subcommands (0.2.0 public shape).
#[derive(Subcommand, Debug)]
pub enum PluginCommand {
    /// Negotiate capabilities with an allowlisted stdio plugin.
    Negotiate {
        /// Plugin program to spawn (must be allowlisted via `--allow`).
        program: PathBuf,
        /// Argument passed to the plugin program (repeatable).
        #[arg(long = "arg")]
        args: Vec<String>,
        /// Allowlisted program path (repeatable, deny by default).
        #[arg(long = "allow")]
        allow: Vec<PathBuf>,
        /// Capability the manifest must advertise (repeatable, snake_case).
        #[arg(long = "require")]
        require: Vec<String>,
        /// Capability advertised by the presented manifest (repeatable).
        #[arg(long = "capability")]
        capability: Vec<String>,
        /// Response timeout in seconds.
        #[arg(long, default_value_t = 5)]
        timeout_secs: u64,
        /// Enable sandboxing with these writable directories (repeatable).
        #[arg(long = "sandbox-write")]
        sandbox_write: Vec<PathBuf>,
        /// Read-confined directories under sandbox (repeatable, Linux).
        #[arg(long = "sandbox-read")]
        sandbox_read: Vec<PathBuf>,
        /// Deny network access under sandbox (implies sandbox).
        #[arg(long = "no-network")]
        no_network: bool,
        /// Explicitly run without sandbox (not recommended for untrusted plugins).
        #[arg(long = "no-sandbox")]
        no_sandbox: bool,
    },
}

/// Full plugin CLI used by the binary (includes additive install/hook commands).
#[derive(Subcommand, Debug)]
pub enum AppPluginCommand {
    /// Negotiate capabilities with an allowlisted stdio plugin.
    Negotiate {
        /// Plugin program to spawn (must be allowlisted via `--allow`).
        program: PathBuf,
        /// Argument passed to the plugin program (repeatable).
        #[arg(long = "arg")]
        args: Vec<String>,
        /// Allowlisted program path (repeatable, deny by default).
        #[arg(long = "allow")]
        allow: Vec<PathBuf>,
        /// Capability the manifest must advertise (repeatable, snake_case).
        #[arg(long = "require")]
        require: Vec<String>,
        /// Capability advertised by the presented manifest (repeatable).
        #[arg(long = "capability")]
        capability: Vec<String>,
        /// Response timeout in seconds.
        #[arg(long, default_value_t = 5)]
        timeout_secs: u64,
        /// Enable sandboxing with these writable directories (repeatable).
        #[arg(long = "sandbox-write")]
        sandbox_write: Vec<PathBuf>,
        /// Read-confined directories under sandbox (repeatable, Linux).
        #[arg(long = "sandbox-read")]
        sandbox_read: Vec<PathBuf>,
        /// Deny network access under sandbox (implies sandbox).
        #[arg(long = "no-network")]
        no_network: bool,
        /// Explicitly run without sandbox (not recommended for untrusted plugins).
        #[arg(long = "no-sandbox")]
        no_sandbox: bool,
    },
    /// Emit bounded harness context for one client lifecycle event.
    Hook {
        #[arg(value_enum)]
        client: HookClientArg,
        #[arg(value_enum)]
        event: HookEventArg,
    },
    /// Install the AXVORA plugin for one client into this project.
    Install {
        #[arg(value_enum)]
        client: PluginClientArg,
        /// Overwrite plugin files and conflicting MCP settings.
        #[arg(long)]
        force: bool,
    },
    /// Refresh an existing installation (equivalent to install --force).
    Update {
        #[arg(value_enum)]
        client: PluginClientArg,
    },
    /// Report installation state without changing anything.
    Status {
        #[arg(value_enum)]
        client: PluginClientArg,
    },
    /// Remove only the files and configuration entries AXVORA installed.
    Uninstall {
        #[arg(value_enum)]
        client: PluginClientArg,
    },
    /// Safely roll back an installation by removing only AXVORA-owned changes.
    Rollback {
        #[arg(value_enum)]
        client: PluginClientArg,
    },
    /// Check installation, configuration, MCP availability, and project state.
    Doctor {
        #[arg(value_enum)]
        client: PluginClientArg,
    },
}
