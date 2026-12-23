//! Configuration materialization for the agent plugin.
//!
//! JSON documents are merged and rewritten with a `.bak` copy; TOML is edited
//! only inside a marked block so user comments and formatting survive.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};
use toml_edit::{Array, DocumentMut, Item, Table, value};

use crate::error::{HarnessError, Result};

use super::{assets::CODEX_HOOKS, paths::ensure_no_symlink};

const MCP_SERVER: &str = "axvora";

/// Path written into the client configuration, relative to its directory.
#[must_use]
pub fn relative_plugin_path(config: &Path, plugin_dir: &Path) -> String {
    let base = config.parent().unwrap_or_else(|| Path::new("."));
    match plugin_dir.strip_prefix(base) {
        Ok(relative) => format!("./{}", relative.display()),
        Err(_) => plugin_dir.display().to_string(),
    }
}

/// Read a JSON document; a missing or empty file is an empty object.
pub fn read_json(path: &Path) -> Result<Value> {
    let text = read_text(path)?;
    if text.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(&text).map_err(|error| {
        HarnessError::Config(format!("{} is not valid JSON: {error}", path.display()))
    })
}

/// Read a configuration, allowing a missing file but propagating other errors.
pub fn read_text(path: &Path) -> Result<String> {
    Ok(match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error.into()),
    })
}

/// The legacy configuration backup beside the JSON document.
pub fn backup_path(path: &Path) -> PathBuf {
    path.with_extension(format!(
        "{}bak",
        path.extension()
            .and_then(|extension| extension.to_str())
            .map(|extension| format!("{extension}."))
            .unwrap_or_default()
    ))
}

/// Write a JSON document with a backup of the previous contents.
pub fn write_json(root: &Path, path: &Path, document: &Value) -> Result<()> {
    ensure_no_symlink(root, path)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let previous = match fs::read_to_string(path) {
        Ok(previous) => previous,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error.into()),
    };
    if !previous.trim().is_empty() {
        let backup = backup_path(path);
        ensure_no_symlink(root, &backup)?;
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(backup)
        {
            Ok(mut file) => file.write_all(previous.as_bytes())?,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
    }
    let mut text = serde_json::to_string_pretty(document)?;
    text.push('\n');
    fs::write(path, text)?;
    Ok(())
}

fn object<'a>(document: &'a mut Value, what: &str) -> Result<&'a mut Map<String, Value>> {
    document
        .as_object_mut()
        .ok_or_else(|| HarnessError::Config(format!("{what} must be a JSON object")))
}

/// Add the plugin directory and MCP server to an OpenCode configuration.
pub fn merge_opencode(document: &mut Value, plugin_path: &str, force: bool) -> Result<()> {
    let root = object(document, "opencode configuration")?;
    let plugins = root.entry("plugins").or_insert_with(|| json!([]));
    let plugins = plugins
        .as_array_mut()
        .ok_or_else(|| HarnessError::Config("plugins must be an array".to_owned()))?;
    if !plugins
        .iter()
        .any(|entry| entry.as_str() == Some(plugin_path))
    {
        plugins.push(json!(plugin_path));
    }
    let mcp = root.entry("mcp").or_insert_with(|| json!({}));
    let mcp = object(mcp, "mcp configuration")?;
    let servers = mcp.entry("servers").or_insert_with(|| json!({}));
    let servers = object(servers, "mcp.servers")?;
    let desired = json!({
        "type": "local",
        "command": ["axvora-harness", "mcp", "serve"],
    });
    match servers.get(MCP_SERVER) {
        Some(existing) if existing != &desired && !force => {
            return Err(HarnessError::Config(format!(
                "mcp.servers.{MCP_SERVER} already exists with different settings; rerun with --force"
            )));
        }
        _ => {
            servers.insert(MCP_SERVER.to_owned(), desired);
        }
    }
    Ok(())
}

/// Whether an OpenCode configuration already points at this plugin.
#[must_use]
pub fn opencode_configured(document: &Value) -> bool {
    let plugin = document["plugins"].as_array().is_some_and(|plugins| {
        plugins
            .iter()
            .filter_map(Value::as_str)
            .any(|entry| entry.ends_with("/plugins/axvora"))
    });
    let mcp = document["mcp"]["servers"][MCP_SERVER]["command"]
        .as_array()
        .is_some_and(|command| {
            command
                .iter()
                .filter_map(Value::as_str)
                .eq(["axvora-harness", "mcp", "serve"])
        });
    plugin && mcp
}

/// Remove only the entries [`merge_opencode`] added.
pub fn remove_opencode(document: &mut Value, plugin_path: &str) -> bool {
    let Some(root) = document.as_object_mut() else {
        return false;
    };
    let mut changed = false;
    if let Some(plugins) = root.get_mut("plugins").and_then(Value::as_array_mut) {
        let before = plugins.len();
        plugins.retain(|entry| entry.as_str() != Some(plugin_path));
        changed |= plugins.len() != before;
    }
    if let Some(servers) = root
        .get_mut("mcp")
        .and_then(|mcp| mcp.get_mut("servers"))
        .and_then(Value::as_object_mut)
    {
        let desired = json!({"type": "local", "command": ["axvora-harness", "mcp", "serve"]});
        if servers.get(MCP_SERVER) == Some(&desired) {
            changed |= servers.remove(MCP_SERVER).is_some();
        }
    }
    changed
}

fn hook_commands(group: &Value) -> impl Iterator<Item = &str> {
    group["hooks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|handler| handler["command"].as_str())
}

fn is_ours(group: &Value) -> bool {
    hook_commands(group).any(is_our_hook)
}

fn is_our_hook(command: &str) -> bool {
    command.starts_with("axvora-harness plugin hook codex ")
        || command == "axvora-harness plugin hook codex"
}

/// Merge the embedded Codex hook groups, without duplicating handlers.
pub fn merge_codex_hooks(document: &mut Value) -> Result<()> {
    let ours: Value = serde_json::from_str(CODEX_HOOKS)?;
    let our_hooks = ours["hooks"]
        .as_object()
        .ok_or_else(|| HarnessError::Config("embedded Codex hooks are malformed".to_owned()))?;
    let root = object(document, "Codex hooks document")?;
    let hooks = root.entry("hooks").or_insert_with(|| json!({}));
    let hooks = object(hooks, "hooks")?;
    for (event, groups) in our_hooks {
        let target = hooks.entry(event.clone()).or_insert_with(|| json!([]));
        let target = target
            .as_array_mut()
            .ok_or_else(|| HarnessError::Config(format!("hooks.{event} must be an array")))?;
        for group in groups.as_array().into_iter().flatten() {
            if !target.iter().any(|existing| {
                hook_commands(existing)
                    .any(|command| hook_commands(group).any(|candidate| candidate == command))
            }) {
                target.push(group.clone());
            }
        }
    }
    Ok(())
}

/// Whether any AXVORA hook handler is present.
#[must_use]
pub fn codex_hooks_configured(document: &Value) -> bool {
    document["hooks"]
        .as_object()
        .into_iter()
        .flat_map(|hooks| hooks.values())
        .filter_map(Value::as_array)
        .flatten()
        .any(is_ours)
}

/// Remove AXVORA handlers, keeping every other handler in the same group.
pub fn remove_codex_hooks(document: &mut Value) -> bool {
    let Some(hooks) = document.get_mut("hooks").and_then(Value::as_object_mut) else {
        return false;
    };
    let mut changed = false;
    hooks.retain(|_, groups| {
        let Some(groups) = groups.as_array_mut() else {
            return true;
        };
        groups.retain_mut(|group| {
            let Some(handlers) = group.get_mut("hooks").and_then(Value::as_array_mut) else {
                return true;
            };
            let before = handlers.len();
            handlers.retain(|handler| !handler["command"].as_str().is_some_and(is_our_hook));
            changed |= handlers.len() != before;
            handlers.len() == before || !handlers.is_empty()
        });
        !groups.is_empty()
    });
    changed
}

/// Add or refresh the AXVORA MCP server table, preserving every other
/// table, comment, and formatting choice.
pub fn merge_codex_toml(text: &str, force: bool) -> Result<String> {
    let mut document: DocumentMut = if text.trim().is_empty() {
        DocumentMut::new()
    } else {
        text.parse()
            .map_err(|error| HarnessError::Config(format!("config.toml is invalid: {error}")))?
    };
    let root = document.as_table_mut();
    if !root.contains_key("mcp_servers") {
        root.insert("mcp_servers", Item::Table(Table::new()));
    }
    let servers = root
        .get_mut("mcp_servers")
        .and_then(Item::as_table_mut)
        .ok_or_else(|| HarnessError::Config("mcp_servers must be a TOML table".to_owned()))?;
    if servers
        .get(MCP_SERVER)
        .is_some_and(|server| !our_codex_server(server))
        && !force
    {
        return Err(HarnessError::Config(
            "mcp_servers.axvora has different settings; rerun with --force".to_owned(),
        ));
    }
    let mut server = Table::new();
    server.insert("command", value("axvora-harness"));
    let mut args = Array::new();
    args.push("mcp");
    args.push("serve");
    server.insert("args", value(args));
    servers.insert(MCP_SERVER, Item::Table(server));
    Ok(document.to_string())
}

fn our_codex_server(server: &Item) -> bool {
    let Some(table) = server.as_table() else {
        return false;
    };
    table.len() == 2
        && table.get("command").and_then(Item::as_str) == Some("axvora-harness")
        && table
            .get("args")
            .and_then(Item::as_array)
            .is_some_and(|args| {
                args.iter()
                    .filter_map(|arg| arg.as_str())
                    .eq(["mcp", "serve"])
                    && args.len() == 2
            })
}

/// Whether the AXVORA MCP server is already configured.
#[must_use]
pub fn codex_toml_configured(text: &str) -> bool {
    text.parse::<DocumentMut>()
        .ok()
        .and_then(|document| {
            document
                .get("mcp_servers")
                .and_then(Item::as_table)
                .and_then(|servers| servers.get(MCP_SERVER))
                .map(|_| true)
        })
        .unwrap_or(false)
}

/// Remove only the AXVORA MCP server table.
#[must_use]
pub fn remove_codex_toml(text: &str) -> String {
    let Ok(mut document) = text.parse::<DocumentMut>() else {
        return text.to_owned();
    };
    let Some(servers) = document.get_mut("mcp_servers").and_then(Item::as_table_mut) else {
        return text.to_owned();
    };
    if !servers.get(MCP_SERVER).is_some_and(our_codex_server) {
        return text.to_owned();
    }
    servers.remove(MCP_SERVER);
    let empty = servers.is_empty();
    if empty {
        document.as_table_mut().remove("mcp_servers");
    }
    document.to_string()
}
