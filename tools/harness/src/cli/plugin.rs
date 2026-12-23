//! `plugin` command: policy-gated capability negotiation with an external
//! stdio plugin. The plugin program must be allowlisted and the presented
//! manifest must advertise every required capability before any process
//! starts (see `crate::plugin_policy`).

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{
    AppPluginCommand, HookClientArg, HookEventArg, PluginClientArg, print_json,
};
use crate::contracts::{Capability, CapabilityManifest};
use crate::error::{HarnessError, Result};
use crate::plugin_hook::{self, Client, Event};
use crate::plugin_package;
use crate::plugin_policy::PluginPolicy;
use crate::plugin_stdio::{PluginError, StdioPlugin};
use crate::sandbox::SandboxPolicy;

/// Parsed `plugin negotiate` arguments.
pub struct NegotiateArgs {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub allow: Vec<PathBuf>,
    pub require: Vec<String>,
    pub capability: Vec<String>,
    pub timeout_secs: u64,
    pub sandbox_write: Vec<PathBuf>,
    pub sandbox_read: Vec<PathBuf>,
    pub no_network: bool,
    pub no_sandbox: bool,
}

impl NegotiateArgs {
    /// Sandboxing is on by default for CLI-invoked (untrusted) plugins:
    /// no writable directories and no network unless explicitly granted.
    /// `--no-sandbox` is the only opt-out.
    fn sandbox_policy(&self) -> Option<SandboxPolicy> {
        if self.no_sandbox {
            return None;
        }
        Some(SandboxPolicy {
            read_paths: self.sandbox_read.clone(),
            write_paths: self.sandbox_write.clone(),
            network: !self.no_network,
        })
    }
}

fn parse_capability(name: &str) -> Result<Capability> {
    serde_json::from_value::<Capability>(serde_json::Value::String(name.to_string()))
        .map_err(|_| HarnessError::Usage(format!("unknown capability: {name}")))
}

fn to_refused(error: PluginError) -> HarnessError {
    HarnessError::Refused(error.to_string())
}

/// Execute `plugin hook`: forward one bounded lifecycle event to the shared
/// dispatcher. Hooks are advisory, so this path never opens a session or
/// mutates harness state.
pub fn hook(root: &Path, client: HookClientArg, event: HookEventArg) -> Result<()> {
    let client = match client {
        HookClientArg::Opencode => Client::Opencode,
        HookClientArg::Codex => Client::Codex,
    };
    let event = match event {
        HookEventArg::SessionStart => Event::SessionStart,
        HookEventArg::UserPromptSubmit => Event::UserPromptSubmit,
        HookEventArg::PreToolUse => Event::PreToolUse,
        HookEventArg::PostToolUse => Event::PostToolUse,
        HookEventArg::PreCompact => Event::PreCompact,
        HookEventArg::PostCompact => Event::PostCompact,
        HookEventArg::SubagentStart => Event::SubagentStart,
        HookEventArg::SubagentStop => Event::SubagentStop,
        HookEventArg::Stop => Event::Stop,
        HookEventArg::SessionEnd => Event::SessionEnd,
        HookEventArg::Interrupt => Event::Interrupt,
    };
    plugin_hook::run(root, client, event)
}

/// Route installation/status/uninstall, which need no open session.
pub fn package_command(root: &Path, command: AppPluginCommand, json: bool) -> Result<()> {
    match command {
        AppPluginCommand::Install { client, force } => install(root, client, force, json),
        AppPluginCommand::Update { client } => install(root, client, true, json),
        AppPluginCommand::Status { client } => status(root, client, json),
        AppPluginCommand::Uninstall { client } => uninstall(root, client, json),
        AppPluginCommand::Rollback { client } => rollback(root, client, json),
        AppPluginCommand::Doctor { client } => doctor(root, client, json),
        // Negotiation and hooks are handled before the session is opened.
        AppPluginCommand::Negotiate { .. } | AppPluginCommand::Hook { .. } => Ok(()),
    }
}

fn install(root: &Path, client: PluginClientArg, force: bool, json: bool) -> Result<()> {
    let report = plugin_package::install(root, client.into(), force)?;
    if json {
        return print_json(&serde_json::json!({
            "client": report.client.to_string(),
            "config": report.config,
            "written": report.written,
            "notes": report.notes,
        }));
    }
    println!("installed axvora plugin for {}", report.client);
    println!("  config: {}", report.config.display());
    for path in &report.written {
        println!("  wrote {}", path.display());
    }
    for note in &report.notes {
        println!("  note: {note}");
    }
    Ok(())
}

fn status(root: &Path, client: PluginClientArg, json: bool) -> Result<()> {
    let report = plugin_package::status(root, client.into())?;
    if json {
        return print_json(&serde_json::json!({
            "client": report.client.to_string(),
            "installed": report.installed,
            "configured": report.configured,
            "mcp_available": report.mcp_available,
            "rollback_available": report.rollback_available,
            "version": report.version,
            "config": report.config,
            "files": report.files.iter().map(|file| serde_json::json!({
                "path": file.path,
                "present": file.present,
                "current": file.current,
            })).collect::<Vec<_>>(),
        }));
    }
    println!(
        "{}: {} (config {})",
        report.client,
        if report.installed && report.configured {
            "installed and configured"
        } else if report.installed {
            "installed, configuration missing"
        } else {
            "not installed"
        },
        report.config.display()
    );
    if !report.mcp_available {
        println!(
            "  warning: this build lacks the mcp feature; the configured MCP server cannot start"
        );
    }
    if report.rollback_available {
        println!("  rollback snapshot available");
    }
    for file in &report.files {
        println!(
            "  {} {}",
            if file.current {
                "current"
            } else if file.present {
                "drifted"
            } else {
                "missing"
            },
            file.path.display()
        );
    }
    Ok(())
}

fn uninstall(root: &Path, client: PluginClientArg, json: bool) -> Result<()> {
    let report = plugin_package::uninstall(root, client.into())?;
    if json {
        return print_json(&serde_json::json!({
            "client": report.client.to_string(),
            "removed": report.removed,
            "config": report.config,
            "config_changed": report.config_changed,
        }));
    }
    println!(
        "uninstalled axvora plugin for {} ({} files, config {})",
        report.client,
        report.removed.len(),
        if report.config_changed {
            "updated"
        } else {
            "unchanged"
        }
    );
    Ok(())
}

fn rollback(root: &Path, client: PluginClientArg, json: bool) -> Result<()> {
    let report = plugin_package::rollback(root, client.into())?;
    if json {
        return print_json(&serde_json::json!({
            "client": report.client.to_string(),
            "config": report.config,
            "restored_files": report.restored_files,
            "removed_files": report.removed_files,
        }));
    }
    println!(
        "rolled back axvora plugin for {} ({} restored, {} removed)",
        report.client,
        report.restored_files.len(),
        report.removed_files.len()
    );
    Ok(())
}

fn doctor(root: &Path, client: PluginClientArg, json: bool) -> Result<()> {
    let status = plugin_package::status(root, client.into())?;
    let checks = [
        ("project-initialized", root.join(".harness").is_dir()),
        ("plugin-files-current", status.installed),
        ("client-configured", status.configured),
        ("mcp-server-available", status.mcp_available),
    ];
    let healthy = checks.iter().all(|(_, passed)| *passed);
    if json {
        print_json(&serde_json::json!({
            "client": status.client.to_string(),
            "healthy": healthy,
            "config": status.config,
            "version": status.version,
            "checks": checks.iter().map(|(name, passed)| serde_json::json!({
                "name": name,
                "passed": passed,
            })).collect::<Vec<_>>(),
        }))?;
    } else {
        println!(
            "{}: {}",
            status.client,
            if healthy {
                "healthy"
            } else {
                "attention needed"
            }
        );
        for (name, passed) in checks {
            println!("  {} {name}", if passed { "ok  " } else { "fail" });
        }
    }
    if healthy {
        Ok(())
    } else {
        Err(HarnessError::Refused(
            "plugin doctor found failing checks".to_owned(),
        ))
    }
}

/// Execute `plugin negotiate`: policy-check, spawn, negotiate, report.
pub fn negotiate(root: &Path, args: NegotiateArgs, json: bool) -> Result<()> {
    let mut required = Vec::with_capacity(args.require.len());
    for name in &args.require {
        required.push(parse_capability(name)?);
    }
    let mut advertised = Vec::with_capacity(args.capability.len());
    for name in &args.capability {
        advertised.push(parse_capability(name)?);
    }
    let manifest = CapabilityManifest::new(advertised);
    let policy = PluginPolicy::new(args.allow.iter().cloned())
        .require_capabilities(required.iter().copied());
    let arg_refs: Vec<&str> = args.args.iter().map(String::as_str).collect();

    // Admission policy applies on every path, sandboxed or not.
    policy
        .check(&args.program, &manifest)
        .map_err(|denial| to_refused(PluginError::PolicyDenied(denial)))?;
    let sandbox = args.sandbox_policy();
    let timeout = Duration::from_secs(args.timeout_secs.max(1));
    let mut plugin = match &sandbox {
        Some(sandbox_policy) => StdioPlugin::spawn_sandboxed(
            sandbox_policy,
            &args.program,
            &arg_refs,
            Some(root),
            timeout,
        ),
        None => StdioPlugin::spawn_with_policy(
            &policy,
            &args.program,
            &arg_refs,
            Some(root),
            timeout,
            &manifest,
        ),
    }
    .map_err(to_refused)?;

    let negotiated = plugin
        .negotiate(1, &manifest, &required)
        .map_err(to_refused);
    plugin.shutdown();
    let negotiated = negotiated?;

    if json {
        print_json(&serde_json::json!({
            "status": "negotiated",
            "contract_version": manifest.contract_version,
            "negotiated": negotiated,
            "sandbox": sandbox.is_some(),
        }))
    } else {
        println!("negotiated capabilities:");
        for capability in &negotiated {
            println!("  {capability:?}");
        }
        Ok(())
    }
}
