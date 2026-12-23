//! Goal lease and checkpoint tools for the harness MCP server.
//!
//! A goal lease is the single continuation authority; checkpoints are the
//! durable handoff state a later session consumes. Both wrap [`crate::goal`]
//! and never reimplement its fencing or validation.

use std::path::Path;

use serde_json::{Value, json};

use crate::error::{HarnessError, Result};
use crate::store::Harness;

/// Tool definitions.
pub fn tools() -> Vec<Value> {
    vec![
        tool(
            "axvora_goal_lease",
            "Acquire, renew, or release the goal continuation lease. Mutating and fenced by epoch.",
            json!({
                "id": { "type": "string" },
                "epoch": { "type": "integer", "minimum": 1 },
                "action": { "type": "string", "enum": ["acquire", "renew", "release"], "default": "acquire" }
            }),
            &["id"],
        ),
        tool(
            "axvora_goal_checkpoint",
            "Record a durable checkpoint with the current goal lease epoch. Mutating.",
            json!({
                "id": { "type": "string" },
                "epoch": { "type": "integer", "minimum": 1 },
                "summary": { "type": "string" }
            }),
            &["id", "epoch", "summary"],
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
            "additionalProperties": false,
        }
    })
}

/// Dispatch a goal tool; `None` means "not a goal tool".
pub fn call(
    root: &Path,
    agent: Option<&str>,
    name: &str,
    arguments: &Value,
) -> Option<Result<Value>> {
    let handler: fn(&Path, Option<&str>, &Value) -> Result<Value> = match name {
        "axvora_goal_lease" => goal_lease,
        "axvora_goal_checkpoint" => goal_checkpoint,
        _ => return None,
    };
    Some(handler(root, agent, arguments))
}

fn required<'a>(arguments: &'a Value, key: &str) -> Result<&'a str> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| HarnessError::Usage(format!("{key} is required")))
}

fn open(root: &Path, agent: Option<&str>) -> Result<Harness> {
    let h = Harness::open(root)?;
    h.set_agent(agent);
    Ok(h)
}

fn goal_lease(root: &Path, agent: Option<&str>, arguments: &Value) -> Result<Value> {
    let h = open(root, agent)?;
    let id = required(arguments, "id")?;
    let epoch = || {
        arguments
            .get("epoch")
            .and_then(Value::as_u64)
            .filter(|epoch| *epoch > 0)
            .ok_or_else(|| {
                HarnessError::Usage("epoch is required for renewal or release".to_owned())
            })
    };
    match arguments
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("acquire")
    {
        "acquire" => {
            let lease = crate::goal::acquire_lease(&h, id)?;
            Ok(json!({
                "action": "acquire",
                "session": lease.session,
                "epoch": lease.epoch,
                "expires_at": lease.expires_at,
            }))
        }
        "renew" => {
            let lease = crate::goal::renew_lease(&h, id, epoch()?)?;
            Ok(json!({
                "action": "renew",
                "session": lease.session,
                "epoch": lease.epoch,
                "expires_at": lease.expires_at,
            }))
        }
        "release" => {
            crate::goal::release_lease(&h, id, epoch()?)?;
            Ok(json!({ "action": "release", "goal": id }))
        }
        other => Err(HarnessError::Usage(format!(
            "unknown lease action '{other}'"
        ))),
    }
}

fn goal_checkpoint(root: &Path, agent: Option<&str>, arguments: &Value) -> Result<Value> {
    let h = open(root, agent)?;
    let checkpoint = crate::goal::checkpoint(
        &h,
        required(arguments, "id")?,
        required(arguments, "summary")?,
        arguments["epoch"]
            .as_u64()
            .filter(|epoch| *epoch > 0)
            .ok_or_else(|| HarnessError::Usage("goal lease epoch is required".to_owned()))?,
    )?;
    Ok(json!({
        "id": checkpoint.id,
        "session": checkpoint.session,
        "summary": checkpoint.summary,
        "status": checkpoint.status,
        "fingerprint": checkpoint.fingerprint,
        "completed_tasks": checkpoint.completed_tasks,
        "open_blockers": checkpoint.open_blockers,
        "created_at": checkpoint.created_at,
    }))
}
