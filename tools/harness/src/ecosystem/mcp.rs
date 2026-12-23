//! MCP tools for ecosystem collaboration.
//!
//! Every tool takes an explicit `project_root` (a directory containing
//! `axvora-ecosystem.toml`) and a registered `session`; repository arguments
//! are resolved and authorized against that root by [`Ecosystem`]. Tool
//! arguments are untrusted input, so all bounds and checks live in the
//! ecosystem methods rather than here.

use std::path::Path;

use serde_json::{Value, json};

use crate::error::{HarnessError, Result};
use crate::model::{MessageKind, Recipient};

use super::{BoardKind, ClaimKind, ClaimRequest, Ecosystem};

/// Tool definitions advertised by the harness MCP adapter.
pub fn tools() -> Vec<Value> {
    vec![
        tool(
            "axvora_eco_status",
            "Show ecosystem coordination sessions, claims, storage size, and context cost.",
            json!({"project_root": {"type": "string"}, "repo": {"type": "string"}}),
            &["project_root"],
        ),
        tool(
            "axvora_eco_register",
            "Register (or heartbeat) a session for one repository in the ecosystem.",
            json!({
                "project_root": {"type": "string"},
                "session": {"type": "string"},
                "agent": {"type": "string"},
                "repo": {"type": "string"},
                "ecosystem_scope": {"type": "boolean"}
            }),
            &["project_root", "session", "agent", "repo"],
        ),
        tool(
            "axvora_eco_send",
            "Send a durable cross-repository coordination message.",
            json!({
                "project_root": {"type": "string"},
                "session": {"type": "string"},
                "to": {"type": "string", "description": "broadcast, agent:<name>, session:<id>, or a bare agent name"},
                "kind": {"type": "string"},
                "subject": {"type": "string"},
                "body": {"type": "string"}
            }),
            &["project_root", "session", "to", "subject"],
        ),
        tool(
            "axvora_eco_inbox",
            "Read this session's pending ecosystem mail (optionally acknowledging it).",
            json!({
                "project_root": {"type": "string"},
                "session": {"type": "string"},
                "all": {"type": "boolean"},
                "ack": {"type": "boolean"}
            }),
            &["project_root", "session"],
        ),
        tool(
            "axvora_eco_ack",
            "Acknowledge specific ecosystem messages.",
            json!({
                "project_root": {"type": "string"},
                "session": {"type": "string"},
                "ids": {"type": "array", "items": {"type": "string"}}
            }),
            &["project_root", "session", "ids"],
        ),
        tool(
            "axvora_eco_claim",
            "Acquire a repository-scoped or ecosystem-scoped claim.",
            json!({
                "project_root": {"type": "string"},
                "session": {"type": "string"},
                "repo": {"type": "string"},
                "kind": {"type": "string"},
                "scope": {"type": "array", "items": {"type": "string"}},
                "reason": {"type": "string"},
                "ttl_secs": {"type": "integer"},
                "takeover": {"type": "boolean"}
            }),
            &["project_root", "session", "scope"],
        ),
        tool(
            "axvora_eco_release",
            "Release one claim owned by this session.",
            json!({
                "project_root": {"type": "string"},
                "session": {"type": "string"},
                "id": {"type": "string"}
            }),
            &["project_root", "session", "id"],
        ),
        tool(
            "axvora_eco_board",
            "Read the shared board after a sequence cursor.",
            json!({
                "project_root": {"type": "string"},
                "since": {"type": "integer"},
                "limit": {"type": "integer"}
            }),
            &["project_root"],
        ),
        tool(
            "axvora_eco_board_post",
            "Append a note, decision, or contract entry to the shared board.",
            json!({
                "project_root": {"type": "string"},
                "session": {"type": "string"},
                "kind": {"type": "string"},
                "repo": {"type": "string"},
                "summary": {"type": "string"},
                "body": {"type": "string"},
                "refs": {"type": "array", "items": {"type": "string"}},
                "supersedes": {"type": "string"}
            }),
            &["project_root", "session", "kind", "summary"],
        ),
        tool(
            "axvora_eco_notify_contract",
            "Notify repositories that depend on a changed contract.",
            json!({
                "project_root": {"type": "string"},
                "session": {"type": "string"},
                "repo": {"type": "string"},
                "contract": {"type": "string"},
                "summary": {"type": "string"},
                "body": {"type": "string"},
                "all": {"type": "boolean"}
            }),
            &["project_root", "session", "repo", "contract", "summary"],
        ),
    ]
}

fn tool(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": {
            "type": "object",
            "properties": properties,
            "required": required,
        }
    })
}

/// Dispatch an ecosystem tool; `None` means "not an ecosystem tool".
pub fn call(name: &str, arguments: &Value) -> Option<Result<Value>> {
    let handler: fn(&Value) -> Result<Value> = match name {
        "axvora_eco_status" => status,
        "axvora_eco_register" => register,
        "axvora_eco_send" => send,
        "axvora_eco_inbox" => inbox,
        "axvora_eco_ack" => ack,
        "axvora_eco_claim" => claim,
        "axvora_eco_release" => release,
        "axvora_eco_board" => board,
        "axvora_eco_board_post" => board_post,
        "axvora_eco_notify_contract" => notify_contract,
        _ => return None,
    };
    Some(handler(arguments))
}

fn root(arguments: &Value) -> Result<Ecosystem> {
    let path = required(arguments, "project_root")?;
    Ecosystem::open_root(Path::new(path))
}

fn required<'a>(arguments: &'a Value, key: &str) -> Result<&'a str> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| HarnessError::Usage(format!("{key} is required")))
}

fn optional<'a>(arguments: &'a Value, key: &str) -> Option<&'a str> {
    arguments.get(key).and_then(Value::as_str)
}

fn flag(arguments: &Value, key: &str) -> bool {
    arguments.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn strings(arguments: &Value, key: &str) -> Result<Vec<String>> {
    let values = arguments
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| HarnessError::Usage(format!("{key} must be an array of strings")))?;
    values
        .iter()
        .map(|value| {
            value
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| HarnessError::Usage(format!("{key} must contain strings")))
        })
        .collect()
}

fn recipient(value: &str) -> Result<Recipient> {
    let value = value.trim();
    if value == "broadcast" {
        return Ok(Recipient::Broadcast);
    }
    if let Some(agent) = value.strip_prefix("agent:") {
        return Ok(Recipient::Agent {
            agent: agent.to_owned(),
        });
    }
    if let Some(session) = value.strip_prefix("session:") {
        return Ok(Recipient::Session {
            session: session.to_owned(),
        });
    }
    if value.is_empty() {
        return Err(HarnessError::Usage("empty recipient".to_owned()));
    }
    Ok(Recipient::Agent {
        agent: value.to_owned(),
    })
}

fn status(arguments: &Value) -> Result<Value> {
    let ecosystem = root(arguments)?;
    let repo = optional(arguments, "repo");
    if let Some(repo) = repo {
        ecosystem.authorize_repo(repo)?;
    }
    let sessions: Vec<_> = ecosystem
        .sessions()?
        .into_iter()
        .filter(|session| repo.is_none_or(|repo| session.repo == repo))
        .collect();
    Ok(json!({"metrics": ecosystem.metrics()?, "sessions": sessions}))
}

fn register(arguments: &Value) -> Result<Value> {
    let ecosystem = root(arguments)?;
    let session = ecosystem.register(
        required(arguments, "session")?,
        required(arguments, "agent")?,
        required(arguments, "repo")?,
        flag(arguments, "ecosystem_scope"),
    )?;
    Ok(json!(session))
}

fn send(arguments: &Value) -> Result<Value> {
    let ecosystem = root(arguments)?;
    let kind = optional(arguments, "kind")
        .map(|kind| {
            MessageKind::parse(kind)
                .ok_or_else(|| HarnessError::Usage(format!("unknown message kind '{kind}'")))
        })
        .transpose()?
        .unwrap_or(MessageKind::Note);
    let id = ecosystem.send(
        required(arguments, "session")?,
        recipient(required(arguments, "to")?)?,
        kind,
        required(arguments, "subject")?,
        optional(arguments, "body").unwrap_or(""),
        optional(arguments, "task").map(str::to_owned),
        Vec::new(),
        optional(arguments, "goal").map(str::to_owned),
    )?;
    Ok(json!({"id": id}))
}

fn inbox(arguments: &Value) -> Result<Value> {
    let ecosystem = root(arguments)?;
    let pending = ecosystem.inbox(
        required(arguments, "session")?,
        flag(arguments, "all"),
        flag(arguments, "ack"),
    )?;
    Ok(json!(pending))
}

fn ack(arguments: &Value) -> Result<Value> {
    let ecosystem = root(arguments)?;
    let count =
        ecosystem.ack_messages(required(arguments, "session")?, &strings(arguments, "ids")?)?;
    Ok(json!({"acknowledged": count}))
}

fn claim(arguments: &Value) -> Result<Value> {
    let ecosystem = root(arguments)?;
    let kind = optional(arguments, "kind")
        .map(|kind| {
            ClaimKind::parse(kind)
                .ok_or_else(|| HarnessError::Usage(format!("unknown claim kind '{kind}'")))
        })
        .transpose()?
        .unwrap_or(ClaimKind::File);
    let mut request = ClaimRequest::new(
        required(arguments, "session")?,
        strings(arguments, "scope")?,
    );
    request.repo = optional(arguments, "repo").map(str::to_owned);
    request.kind = kind;
    request.reason = optional(arguments, "reason").unwrap_or("").to_owned();
    request.ttl_secs = arguments.get("ttl_secs").and_then(Value::as_u64);
    request.takeover = flag(arguments, "takeover");
    Ok(json!(ecosystem.acquire_claim(&request)?))
}

fn release(arguments: &Value) -> Result<Value> {
    let ecosystem = root(arguments)?;
    Ok(json!(ecosystem.release_claim(
        required(arguments, "id")?,
        required(arguments, "session")?,
    )?))
}

fn board(arguments: &Value) -> Result<Value> {
    let ecosystem = root(arguments)?;
    let since = arguments.get("since").and_then(Value::as_u64).unwrap_or(0);
    let limit = arguments
        .get("limit")
        .and_then(Value::as_u64)
        .map(|limit| limit as usize);
    Ok(json!(ecosystem.board_read(since, limit)?))
}

fn board_post(arguments: &Value) -> Result<Value> {
    let ecosystem = root(arguments)?;
    let kind_text = required(arguments, "kind")?;
    let kind = BoardKind::parse(kind_text)
        .ok_or_else(|| HarnessError::Usage(format!("unknown board kind '{kind_text}'")))?;
    let refs = arguments
        .get("refs")
        .map(|_| strings(arguments, "refs"))
        .transpose()?
        .unwrap_or_default();
    Ok(json!(ecosystem.board_append(
        kind,
        required(arguments, "session")?,
        optional(arguments, "repo").map(str::to_owned),
        required(arguments, "summary")?,
        optional(arguments, "body").unwrap_or(""),
        refs,
        optional(arguments, "supersedes").map(str::to_owned),
    )?))
}

fn notify_contract(arguments: &Value) -> Result<Value> {
    let ecosystem = root(arguments)?;
    Ok(json!(ecosystem.notify_contract_change(
        required(arguments, "session")?,
        required(arguments, "repo")?,
        required(arguments, "contract")?,
        required(arguments, "summary")?,
        optional(arguments, "body").unwrap_or(""),
        flag(arguments, "all"),
    )?))
}
