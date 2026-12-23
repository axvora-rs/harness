//! Portable agent-plugin packaging and installation.
//!
//! One shared manifest (`tools/harness/plugins/axvora/plugin.json`) is authoritative; this
//! module materializes the client-specific views. Installation only touches an
//! explicit destination directory, records what it owns, and never edits a
//! global user configuration. Existing configuration is merged and backed up,
//! JSONC files are refused rather than rewritten, and uninstall removes only
//! entries the AXVORA plugin added.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::error::{HarnessError, Result};

mod assets;
mod config;
mod ownership;
mod paths;
mod plan;
mod transaction;

use assets::{CODEX_HOOKS, OPENCODE_ASSETS};
pub use assets::{PLUGIN_ID, PLUGIN_VERSION};
use paths::{
    VERSION_FILE, codex_config, codex_hooks, ensure_no_symlink, opencode_config, plugin_dir,
};

/// Client whose plugin files are managed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Client {
    Opencode,
    Codex,
}

impl Client {
    fn as_str(self) -> &'static str {
        match self {
            Self::Opencode => "opencode",
            Self::Codex => "codex",
        }
    }
}

/// Result of one install or update.
#[derive(Debug)]
pub struct InstallReport {
    pub client: Client,
    pub config: PathBuf,
    pub written: Vec<PathBuf>,
    pub notes: Vec<String>,
}

/// One managed file's state.
#[derive(Debug)]
pub struct FileStatus {
    pub path: PathBuf,
    pub present: bool,
    pub current: bool,
}

/// Installation status for one client.
#[derive(Debug)]
pub struct StatusReport {
    pub client: Client,
    pub installed: bool,
    pub files: Vec<FileStatus>,
    pub config: PathBuf,
    pub configured: bool,
    pub version: Option<String>,
    /// Whether this binary can serve the MCP endpoint the config points at.
    pub mcp_available: bool,
    /// Whether a committed rollback snapshot exists.
    pub rollback_available: bool,
}

/// Result of uninstall.
#[derive(Debug)]
pub struct UninstallReport {
    pub client: Client,
    pub removed: Vec<PathBuf>,
    pub config: PathBuf,
    pub config_changed: bool,
}

/// Install or update one client's plugin files under `root`.
pub fn install(root: &Path, client: Client, force: bool) -> Result<InstallReport> {
    let _lock = transaction::InstallLock::acquire(root)?;
    transaction::ensure_ready(root, client)?;
    let config_path = match client {
        Client::Opencode => opencode_config(root)?,
        Client::Codex => codex_config(root),
    };
    let managed = paths::managed_files(root, client);
    for path in managed.iter().chain([&config_path]) {
        ensure_no_symlink(root, path)?;
    }
    let json_path = match client {
        Client::Opencode => &config_path,
        Client::Codex => managed
            .first()
            .ok_or_else(|| HarnessError::Config("missing Codex hooks path".to_owned()))?,
    };
    ensure_no_symlink(root, &config::backup_path(json_path))?;
    // Validate before replacing an existing rollback point.
    let originals = transaction::originals(&config_path, &managed)?;
    let plan = plan::build(root, client, &config_path, force)?;
    if !plan.unchanged(&originals) {
        apply_plan(root, client, &config_path, &managed, &originals, &plan)?;
    } else if transaction::originals(&config_path, &managed)? != originals {
        return Err(HarnessError::Config(
            "project changed during installation; retry".to_owned(),
        ));
    }
    Ok(InstallReport {
        client,
        config: config_path,
        written: managed,
        notes: match client {
            Client::Opencode => vec![
                "Approve the AXVORA MCP server and plugin in OpenCode before use.".to_owned(),
                "Install approved skills separately into .opencode/skills.".to_owned(),
            ],
            Client::Codex => {
                vec!["Codex requires explicit trust approval for hooks.json entries.".to_owned()]
            }
        },
    })
}

/// Inspect one client's installation without changing anything.
pub fn status(root: &Path, client: Client) -> Result<StatusReport> {
    match client {
        Client::Opencode => {
            let directory = plugin_dir(root);
            let files = OPENCODE_ASSETS
                .iter()
                .map(|asset| {
                    let path = directory.join(asset.path);
                    let present = path.exists();
                    let current = present
                        && fs::read_to_string(&path).is_ok_and(|text| text == asset.content);
                    FileStatus {
                        path,
                        present,
                        current,
                    }
                })
                .collect::<Vec<_>>();
            let installed = files.iter().all(|file| file.current);
            let config_path = opencode_config(root)?;
            let configured = config::read_json(&config_path)
                .map(|document| config::opencode_configured(&document))
                .unwrap_or(false);
            let version = fs::read_to_string(directory.join(VERSION_FILE))
                .ok()
                .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                .and_then(|value| value["version"].as_str().map(str::to_owned));
            Ok(StatusReport {
                client,
                installed,
                files,
                config: config_path,
                configured,
                version,
                mcp_available: cfg!(feature = "mcp"),
                rollback_available: paths::rollback_dir(root, &client.to_string())
                    .join("meta.json")
                    .exists(),
            })
        }
        Client::Codex => {
            let hooks = config::read_json(&codex_hooks(root))?;
            let config_path = codex_config(root);
            let text = fs::read_to_string(&config_path).unwrap_or_default();
            Ok(StatusReport {
                client,
                installed: config::codex_hooks_configured(&hooks),
                files: vec![FileStatus {
                    path: codex_hooks(root),
                    present: hooks_path_exists(root),
                    current: config::codex_hooks_configured(&hooks),
                }],
                config: config_path.clone(),
                configured: config::codex_toml_configured(&text),
                version: None,
                mcp_available: cfg!(feature = "mcp"),
                rollback_available: paths::rollback_dir(root, &client.to_string())
                    .join("meta.json")
                    .exists(),
            })
        }
    }
}

fn hooks_path_exists(root: &Path) -> bool {
    codex_hooks(root).exists()
}

/// Remove only the files and configuration entries this plugin owns.
pub fn uninstall(root: &Path, client: Client) -> Result<UninstallReport> {
    let _lock = transaction::InstallLock::acquire(root)?;
    transaction::ensure_ready(root, client)?;
    let config_path = match client {
        Client::Opencode => opencode_config(root)?,
        Client::Codex => codex_config(root),
    };
    let managed = paths::managed_files(root, client);
    for path in managed.iter().chain([&config_path]) {
        ensure_no_symlink(root, path)?;
    }
    let originals = transaction::originals(&config_path, &managed)?;
    let (plan, report) = plan::uninstall(root, client, &config_path)?;
    if !plan.unchanged(&originals) {
        apply_plan(root, client, &config_path, &managed, &originals, &plan)?;
    } else if transaction::originals(&config_path, &managed)? != originals {
        return Err(HarnessError::Config(
            "project changed during uninstall; retry".to_owned(),
        ));
    }
    Ok(report)
}

fn apply_plan(
    root: &Path,
    client: Client,
    config: &Path,
    managed: &[PathBuf],
    originals: &transaction::Originals,
    plan: &plan::Plan,
) -> Result<()> {
    let mut snapshot = transaction::Snapshot::capture(root, client, config, managed)?;
    snapshot.prepare(plan.config.as_deref(), &plan.files, originals)?;
    snapshot.apply(root, plan.config.as_deref(), &plan.files)?;
    snapshot.commit()
}

/// Restore the state recorded before the last install, refusing if the
/// installation changed since.
pub fn rollback(root: &Path, client: Client) -> Result<transaction::RollbackReport> {
    let _lock = transaction::InstallLock::acquire(root)?;
    transaction::rollback(root, client)
}

/// Keep the embedded Codex hook document reachable for tests and docs.
#[must_use]
pub fn codex_hook_manifest() -> &'static str {
    CODEX_HOOKS
}

/// Shared manifest used to derive the client views.
#[must_use]
pub fn plugin_manifest() -> &'static str {
    assets::PLUGIN_MANIFEST
}

/// Portable MCP server declaration.
#[must_use]
pub fn mcp_manifest() -> &'static str {
    assets::MCP_CONFIG
}

impl std::fmt::Display for Client {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}
