//! Harness engineering-intelligence tools exposed over the MCP adapter.
//!
//! Every tool is read-only unless its description says otherwise, resolves
//! state from the server's project root, and returns bounded JSON. Tool
//! arguments are untrusted: they are validated here and the underlying
//! harness methods keep their own bounds and authorization checks.

use std::path::Path;

use serde_json::{Value, json};

use crate::error::{HarnessError, Result};
use crate::model::{Goal, Task};
use crate::store::Harness;

/// Maximum goals or tasks summarized by one response.
const MAX_ITEMS: usize = 20;
/// Maximum characters of free text echoed back.
const MAX_TEXT: usize = 2_000;
/// Maximum continuation prompt characters returned by one call.
const MAX_PROMPT: usize = 8_000;

/// Tool definitions advertised by the harness MCP server.
pub fn tools() -> Vec<Value> {
    let mut tools = vec![
        tool(
            "axvora_workspace",
            "Discover this AXVORA workspace: project, session identity, active task, goals, and open blockers.",
            json!({}),
            &[],
        ),
        tool(
            "axvora_goal_list",
            "List non-terminal goals (id, title, status, objective summary).",
            json!({ "all": { "type": "boolean" } }),
            &[],
        ),
        tool(
            "axvora_goal_recover",
            "Recover one goal's interrupted state and report the actions taken.",
            json!({ "id": { "type": "string" } }),
            &[],
        ),
        tool(
            "axvora_goal_next",
            "Report the goal's next bounded action. compose=true records a continuation decision and returns its validated prompt (mutating).",
            json!({
                "id": { "type": "string" },
                "compose": { "type": "boolean", "default": false }
            }),
            &[],
        ),
        tool(
            "axvora_task_context",
            "Return bounded task context, its token estimate, and a truncation flag.",
            json!({
                "task": { "type": "string" },
                "profile": { "type": "string" }
            }),
            &[],
        ),
        tool(
            "axvora_learn_recall",
            "Recall approved learned knowledge for this project, bounded by results and tokens.",
            json!({
                "text": { "type": "string" },
                "max_results": { "type": "integer", "minimum": 1, "maximum": 20 },
                "max_tokens": { "type": "integer", "minimum": 1, "maximum": 8000 }
            }),
            &[],
        ),
        tool(
            "axvora_collab_status",
            "Read collaboration presence, intents, and unread mail count for this session.",
            json!({}),
            &[],
        ),
        tool(
            "axvora_collab_inbox",
            "Read this session's collaboration mail. ack=true marks it read (mutating; default false).",
            json!({
                "all": { "type": "boolean" },
                "ack": { "type": "boolean", "default": false }
            }),
            &[],
        ),
        tool(
            "axvora_handoff",
            "Render the current session handoff (read-only).",
            json!({}),
            &[],
        ),
    ];
    tools.extend(crate::mcp_harness_goals::tools());
    tools.extend(crate::mcp_harness_tasks::tools());
    tools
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

/// Dispatch a harness tool; `None` means "not a harness tool".
pub fn call(
    root: &Path,
    agent: Option<&str>,
    name: &str,
    arguments: &Value,
) -> Option<Result<Value>> {
    if let Some(result) = crate::mcp_harness_goals::call(root, agent, name, arguments) {
        return Some(result);
    }
    if let Some(result) = crate::mcp_harness_tasks::call(root, agent, name, arguments) {
        return Some(result);
    }
    let h = match open(root, agent) {
        Ok(h) => h,
        Err(error) => return Some(Err(error)),
    };
    let handler: fn(&Harness, &Value) -> Result<Value> = match name {
        "axvora_workspace" => workspace,
        "axvora_goal_list" => goal_list,
        "axvora_goal_recover" => goal_recover,
        "axvora_goal_next" => goal_next,
        "axvora_task_context" => task_context,
        "axvora_learn_recall" => learn_recall,
        "axvora_collab_status" => collab_status,
        "axvora_collab_inbox" => collab_inbox,
        "axvora_handoff" => handoff,
        _ => return None,
    };
    Some(handler(&h, arguments))
}

fn open(root: &Path, agent: Option<&str>) -> Result<Harness> {
    let h = Harness::open(root)?;
    h.set_agent(agent);
    Ok(h)
}

fn flag(arguments: &Value, key: &str) -> bool {
    arguments.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn optional<'a>(arguments: &'a Value, key: &str) -> Option<&'a str> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
}

fn bounded(value: &str, max: usize) -> String {
    crate::plugin_hook::truncate(value, max)
}

fn goal_summary(goal: &Goal) -> Value {
    json!({
        "id": goal.id,
        "title": bounded(&goal.title, 200),
        "status": goal.status,
        "objective": bounded(&goal.objective, 500),
        "revision": goal.revision,
        "requirements": goal.requirements,
        "lease_owner": goal.lease.as_ref().map(|lease| lease.session.clone()),
        "open_blockers": goal.open_blockers().count(),
        "latest_checkpoint": goal.checkpoints.last().map(|checkpoint| json!({
            "id": checkpoint.id,
            "summary": checkpoint.summary,
            "created_at": checkpoint.created_at,
        })),
    })
}

fn task_summary(task: &Task) -> Value {
    json!({
        "id": task.id,
        "title": bounded(&task.title, 200),
        "requirement": task.requirement,
        "status": task.status,
    })
}

/// Pick the requested goal or the first non-terminal one.
fn target_goal(h: &Harness, id: Option<&str>) -> Result<Goal> {
    if let Some(id) = id {
        return crate::goal::show(h, id);
    }
    crate::goal::list(h, false)?
        .into_iter()
        .next()
        .ok_or_else(|| HarnessError::Usage("no active goal".to_owned()))
}

fn workspace(h: &Harness, _arguments: &Value) -> Result<Value> {
    let snapshot = h.snapshot_full()?;
    let goals = crate::goal::list(h, false)?;
    let identity = h.current_identity()?;
    Ok(json!({
        "root": h.root().display().to_string(),
        "project": h.config.project,
        "harness_version": env!("CARGO_PKG_VERSION"),
        "session": identity.as_ref().map(|(session, _)| session.clone()),
        "agent": identity.as_ref().map(|(_, agent)| agent.clone()),
        "active_task": h.current_active_task(&snapshot),
        "sessions": snapshot.state.sessions.len(),
        "open_blockers": snapshot.open_blockers().count(),
        "goals": goals.iter().take(MAX_ITEMS).map(goal_summary).collect::<Vec<_>>(),
        "goals_truncated": goals.len() > MAX_ITEMS,
    }))
}

fn goal_list(h: &Harness, arguments: &Value) -> Result<Value> {
    let goals = crate::goal::list(h, flag(arguments, "all"))?;
    Ok(json!({
        "goals": goals.iter().take(MAX_ITEMS).map(goal_summary).collect::<Vec<_>>(),
        "count": goals.len(),
        "truncated": goals.len() > MAX_ITEMS,
    }))
}

fn goal_recover(h: &Harness, arguments: &Value) -> Result<Value> {
    let goal = target_goal(h, optional(arguments, "id"))?;
    let actions = crate::goal::recover(h, &goal.id)?;
    Ok(json!({ "goal": goal_summary(&goal), "actions": actions }))
}

fn goal_next(h: &Harness, arguments: &Value) -> Result<Value> {
    let goal = target_goal(h, optional(arguments, "id"))?;
    if flag(arguments, "compose") {
        let decision = crate::goal::decide_round(h, &goal.id)?;
        let prompt = crate::goal::compose(h, &goal.id)?;
        return Ok(json!({
            "goal": goal_summary(&decision.goal),
            "continuation": {
                "outcome": decision.continuation.outcome(),
                "detail": bounded(&decision.continuation.describe(), MAX_TEXT),
            },
            "progress": decision.progress.map(|progress| format!("{progress:?}")),
            "breaker": decision.breaker.map(|breaker| breaker.as_str()),
            "prompt": {
                "id": prompt.id,
                "task": prompt.task,
                "skills": prompt.skills.iter().map(|skill| skill.name.clone()).collect::<Vec<_>>(),
                "context_fingerprint": prompt.context_fingerprint,
                "valid": prompt.validation.valid,
                "text": bounded(&prompt.text, MAX_PROMPT),
            }
        }));
    }
    let session = h.current_identity()?.map(|(session, _)| session);
    let snapshot = h.snapshot_full()?;
    let ready = session
        .as_deref()
        .and_then(|id| crate::goal::ready_task(&snapshot, &goal, id))
        .map(task_summary);
    let review = crate::goal::review(h, &goal.id)?;
    Ok(json!({
        "goal": goal_summary(&goal),
        "session": session,
        "ready_task": ready,
        "recommended": review.recommended,
        "unresolved": review.unresolved,
        "remaining_requirements": review.remaining_requirements,
    }))
}

fn task_context(h: &Harness, arguments: &Value) -> Result<Value> {
    let details = crate::context::assemble_task_context_detailed(
        h,
        optional(arguments, "task"),
        optional(arguments, "profile"),
    )?;
    if details.mandatory_chars > MAX_TEXT {
        return Err(crate::error::HarnessError::Usage(
            "mandatory context exceeds the MCP response limit; use the local context command"
                .into(),
        ));
    }
    let package = details.package;
    let content: String = package.content.chars().take(MAX_TEXT).collect();
    let truncated = details.truncated || content.len() < package.content.len();
    Ok(json!({
        "task": package.task_id,
        "requirement": package.requirement_id,
        "profile": package.profile,
        "estimated_tokens": crate::context::estimate_tokens(&content),
        "max_budget": package.max_budget,
        "content": content,
        "truncated": truncated,
    }))
}

fn learn_recall(h: &Harness, arguments: &Value) -> Result<Value> {
    let mut query = crate::learning::RecallQuery {
        text: bounded(optional(arguments, "text").unwrap_or_default(), 500),
        ..crate::learning::RecallQuery::default()
    };
    query.max_results = arguments
        .get("max_results")
        .and_then(Value::as_u64)
        .map(|value| value.clamp(1, 20) as usize);
    query.max_tokens = arguments
        .get("max_tokens")
        .and_then(Value::as_u64)
        .map(|value| value.clamp(1, 8_000) as usize);
    let report = crate::learning::recall(h, &query)?;
    Ok(serde_json::to_value(report)?)
}

fn collab_status(h: &Harness, _arguments: &Value) -> Result<Value> {
    crate::collaboration::require_enabled(h)?;
    require_existing_session(h)?;
    let status = crate::collaboration::coordination::status(h)?;
    Ok(serde_json::to_value(status)?)
}

fn collab_inbox(h: &Harness, arguments: &Value) -> Result<Value> {
    require_existing_session(h)?;
    let pending =
        crate::collaboration::messaging::inbox(h, flag(arguments, "all"), flag(arguments, "ack"))?;
    Ok(serde_json::to_value(pending)?)
}

fn require_existing_session(h: &Harness) -> Result<()> {
    if h.current_identity()?.is_none() {
        return Err(crate::error::HarnessError::Refused(
            "no session exists; use an authorized task operation first".to_owned(),
        ));
    }
    Ok(())
}

fn handoff(h: &Harness, _arguments: &Value) -> Result<Value> {
    let text = crate::handoff::render(h, &[])?;
    Ok(json!({
        "text": bounded(&text, MAX_TEXT),
        "truncated": text.chars().count() > MAX_TEXT,
    }))
}
