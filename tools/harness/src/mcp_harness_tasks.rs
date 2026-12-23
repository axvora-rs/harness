//! Task, verification, and evidence tools for the harness MCP server.
//!
//! These wrap the existing task lifecycle instead of reimplementing it: leases,
//! fencing, review gates, and evidence recording stay in [`crate::tasks`].
//! `axvora_verify` is dry-run by default so an agent must opt in explicitly
//! before executing project gates.

use std::path::Path;

use serde_json::{Value, json};

use crate::error::Result;
use crate::store::Harness;

const MAX_ITEMS: usize = 50;

/// Tool definitions.
pub fn tools() -> Vec<Value> {
    vec![
        tool(
            "axvora_task_next",
            "Acquire the next ready task lease (or a specific task). Mutating: one owner per task with a fencing epoch.",
            json!({ "task": { "type": "string" } }),
            &[],
        ),
        tool(
            "axvora_task_release",
            "Release this session's task lease using the epoch returned by task_next. Mutating.",
            json!({ "task": { "type": "string" }, "epoch": { "type": "integer", "minimum": 1 } }),
            &["epoch"],
        ),
        tool(
            "axvora_task_show",
            "Show one task, including status, owner, lease, and requirement.",
            json!({ "task": { "type": "string" } }),
            &["task"],
        ),
        tool(
            "axvora_task_complete",
            "Mark this session's task implemented using the epoch returned by task_next. Mutating.",
            json!({ "task": { "type": "string" }, "epoch": { "type": "integer", "minimum": 1 } }),
            &["epoch"],
        ),
        tool(
            "axvora_task_review",
            "Record a review outcome; a passing review moves the task to VERIFYING. Mutating.",
            json!({
                "task": { "type": "string" },
                "pass": { "type": "boolean" },
                "reviewer": { "type": "string" },
                "findings": { "type": "array", "items": { "type": "string" } }
            }),
            &["pass"],
        ),
        tool(
            "axvora_evidence_list",
            "List recorded verification evidence, optionally for one task.",
            json!({ "task": { "type": "string" } }),
            &[],
        ),
        tool(
            "axvora_verify",
            "Verify a task in VERIFYING. Dry-run by default; set dry_run=false to execute the required gates and record evidence.",
            json!({
                "task": { "type": "string" },
                "gates": { "type": "array", "items": { "type": "string" } },
                "dry_run": { "type": "boolean", "default": true }
            }),
            &[],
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

/// Dispatch a task tool; `None` means "not a task tool".
pub fn call(
    root: &Path,
    agent: Option<&str>,
    name: &str,
    arguments: &Value,
) -> Option<Result<Value>> {
    let handler: fn(&Path, Option<&str>, &Value) -> Result<Value> = match name {
        "axvora_task_next" => task_next,
        "axvora_task_release" => task_release,
        "axvora_task_show" => task_show,
        "axvora_task_complete" => task_complete,
        "axvora_task_review" => task_review,
        "axvora_evidence_list" => evidence_list,
        "axvora_verify" => verify,
        _ => return None,
    };
    Some(handler(root, agent, arguments))
}

fn optional<'a>(arguments: &'a Value, key: &str) -> Option<&'a str> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
}

fn epoch(arguments: &Value) -> Result<u64> {
    arguments
        .get("epoch")
        .and_then(Value::as_u64)
        .filter(|epoch| *epoch > 0)
        .ok_or_else(|| {
            crate::error::HarnessError::Usage("a positive lease epoch is required".to_owned())
        })
}

fn open(root: &Path, agent: Option<&str>) -> Result<Harness> {
    let h = Harness::open(root)?;
    h.set_agent(agent);
    Ok(h)
}

fn task_next(root: &Path, agent: Option<&str>, arguments: &Value) -> Result<Value> {
    let h = open(root, agent)?;
    let outcome = crate::tasks::start(&h, optional(arguments, "task"))?;
    Ok(json!({
        "task": outcome.task,
        "status": outcome.status,
        "resumed": outcome.resumed,
        "epoch": outcome.epoch,
    }))
}

fn task_release(root: &Path, agent: Option<&str>, arguments: &Value) -> Result<Value> {
    let h = open(root, agent)?;
    let released =
        crate::tasks::release_fenced(&h, optional(arguments, "task"), Some(epoch(arguments)?))?;
    Ok(json!({ "released": released }))
}

fn task_show(root: &Path, agent: Option<&str>, arguments: &Value) -> Result<Value> {
    let h = open(root, agent)?;
    let task = crate::tasks::show(&h, optional(arguments, "task").unwrap_or_default())?;
    Ok(json!({
        "id": task.id,
        "title": task.title,
        "requirement": task.requirement,
        "status": task.status,
        "owner": task.owner,
        "lease": task.lease,
        "lease_counter": task.lease_counter,
        "priority": task.priority,
    }))
}

fn task_complete(root: &Path, agent: Option<&str>, arguments: &Value) -> Result<Value> {
    let h = open(root, agent)?;
    let task =
        crate::tasks::complete_fenced(&h, optional(arguments, "task"), Some(epoch(arguments)?))?;
    Ok(json!({ "task": task, "status": "IMPLEMENTED" }))
}

fn task_review(root: &Path, agent: Option<&str>, arguments: &Value) -> Result<Value> {
    let h = open(root, agent)?;
    let passed = arguments
        .get("pass")
        .and_then(Value::as_bool)
        .ok_or_else(|| {
            crate::error::HarnessError::Usage("pass (boolean) is required".to_owned())
        })?;
    let reviewer = optional(arguments, "reviewer").unwrap_or("axvora-plugin");
    let findings: Vec<String> = arguments
        .get("findings")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let status =
        crate::tasks::review_outcome(&h, optional(arguments, "task"), passed, reviewer, &findings)?;
    Ok(json!({ "status": status }))
}

fn evidence_list(root: &Path, agent: Option<&str>, arguments: &Value) -> Result<Value> {
    let h = open(root, agent)?;
    let task = optional(arguments, "task");
    let records: Vec<Value> = crate::evidence::load_all(&h)?
        .iter()
        .filter(|record| task.is_none_or(|task| record.task == task))
        .take(MAX_ITEMS)
        .map(|record| {
            json!({
                "id": record.id,
                "task": record.task,
                "requirement": record.requirement,
                "gate": record.gate,
                "status": record.status,
                "level": record.level,
                "exit_code": record.exit_code,
                "finished_at": record.finished_at,
            })
        })
        .collect();
    Ok(json!({ "evidence": records }))
}

fn verify(root: &Path, agent: Option<&str>, arguments: &Value) -> Result<Value> {
    let h = open(root, agent)?;
    let dry_run = arguments
        .get("dry_run")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let gates: Vec<String> = arguments
        .get("gates")
        .and_then(Value::as_array)
        .map(|gates| {
            gates
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let report = crate::tasks::verify(&h, optional(arguments, "task"), &gates, dry_run)?;
    Ok(json!({
        "task": report.task,
        "status": report.status,
        "verification_status": report.verification_status,
        "achieved_level": report.achieved_level,
        "message": report.message,
        "dry_run": report.dry_run,
        "gates": report.gates.iter().map(|gate| json!({
            "gate": gate.gate,
            "scope": gate.scope,
            "status": gate.status,
            "exit_code": gate.exit_code,
            "duration_ms": gate.duration_ms,
            "evidence": gate.evidence,
            "note": gate.note,
        })).collect::<Vec<_>>(),
    }))
}
