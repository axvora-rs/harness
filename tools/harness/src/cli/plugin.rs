//! `plugin` command: policy-gated capability negotiation with an external
//! stdio plugin. The plugin program must be allowlisted and the presented
//! manifest must advertise every required capability before any process
//! starts (see `crate::plugin_policy`).

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::print_json;
use crate::contracts::{Capability, CapabilityManifest};
use crate::error::{HarnessError, Result};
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
