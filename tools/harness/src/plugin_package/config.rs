//! Configuration materialization for the agent plugin.
//!
//! JSON documents are merged and rewritten with a `.bak` copy; TOML is edited
//! only inside a marked block so user comments and formatting survive.

use std::fs;
use std::path::Path;

use serde_json::{Map, Value, json};

use crate::error::{HarnessError, Result};

use super::assets::CODEX_HOOKS;
use super::{TOML_BEGIN, TOML_END};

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
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(json!({})),
        Err(error) => return Err(error.into()),
    };
    if text.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(&text).map_err(|error| {
        HarnessError::Config(format!("{} is not valid JSON: {error}", path.display()))
    })
}

/// Write a JSON document with a backup of the previous contents.
pub fn write_json(path: &Path, document: &Value) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    if let Ok(previous) = fs::read_to_string(path)
        && !previous.trim().is_empty()
    {
        fs::write(
            path.with_extension(format!(
                "{}bak",
                path.extension()
                    .and_then(|extension| extension.to_str())
                    .map(|extension| format!("{extension}."))
                    .unwrap_or_default()
            )),
            previous,
        )?;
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
pub fn remove_opencode(document: &mut Value) -> bool {
    let Some(root) = document.as_object_mut() else {
        return false;
    };
    let mut changed = false;
    if let Some(plugins) = root.get_mut("plugins").and_then(Value::as_array_mut) {
        let before = plugins.len();
        plugins.retain(|entry| {
            !entry
                .as_str()
                .is_some_and(|entry| entry.ends_with("/plugins/axvora"))
        });
        changed |= plugins.len() != before;
    }
    if let Some(servers) = root
        .get_mut("mcp")
        .and_then(|mcp| mcp.get_mut("servers"))
        .and_then(Value::as_object_mut)
    {
        changed |= servers.remove(MCP_SERVER).is_some();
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
    hook_commands(group).any(|command| command.starts_with("axvora-harness plugin hook"))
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

/// Remove AXVORA hook groups, keeping every other handler.
pub fn remove_codex_hooks(document: &mut Value) -> bool {
    let Some(hooks) = document.get_mut("hooks").and_then(Value::as_object_mut) else {
        return false;
    };
    let mut changed = false;
    hooks.retain(|_, groups| {
        let Some(groups) = groups.as_array_mut() else {
            return true;
        };
        let before = groups.len();
        groups.retain(|group| !is_ours(group));
        changed |= groups.len() != before;
        !groups.is_empty()
    });
    changed
}

fn toml_block() -> String {
    format!(
        "{TOML_BEGIN}\n[mcp_servers.{MCP_SERVER}]\ncommand = \"axvora-harness\"\nargs = [\"mcp\", \"serve\"]\n{TOML_END}\n"
    )
}

/// Add or refresh the managed TOML block.
pub fn merge_codex_toml(text: &str) -> Result<String> {
    if let (Some(start), Some(end)) = (text.find(TOML_BEGIN), text.find(TOML_END)) {
        let end = end + TOML_END.len();
        let mut updated = String::with_capacity(text.len());
        updated.push_str(&text[..start]);
        updated.push_str(toml_block().trim_end_matches('\n'));
        updated.push_str(&text[end..]);
        return Ok(updated);
    }
    if text.contains(&format!("[mcp_servers.{MCP_SERVER}]")) {
        return Err(HarnessError::Config(
            "config.toml already defines mcp_servers.axvora; remove it or install manually"
                .to_owned(),
        ));
    }
    let separator = if text.is_empty() || text.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    Ok(format!("{text}{separator}\n{}", toml_block()))
}

/// Remove the managed TOML block.
#[must_use]
pub fn remove_codex_toml(text: &str) -> String {
    let (Some(start), Some(end)) = (text.find(TOML_BEGIN), text.find(TOML_END)) else {
        return text.to_owned();
    };
    let mut end = end + TOML_END.len();
    if text[end..].starts_with('\n') {
        end += 1;
    }
    let start = if start > 0 && text.as_bytes()[start - 1] == b'\n' {
        start - 1
    } else {
        start
    };
    format!("{}{}", &text[..start], &text[end..])
}
