//! Session handoff generation.

use std::process::Command;

use crate::error::Result;
use crate::evidence;
use crate::model::{EvidenceStatus, Goal, TaskStatus};
use crate::store::{Harness, now_rfc3339};

/// Render the handoff document.
pub fn render(h: &Harness, notes: &[String]) -> Result<String> {
    let snapshot = h.snapshot_full()?;
    let requirements = h.requirements()?;
    let records = evidence::load_all(h)?;
    let active_task = h.current_active_task(&snapshot);
    let mut out = String::new();

    out.push_str("# Session handoff\n\n");
    out.push_str(&format!("Generated: {}\n\n", now_rfc3339()));
    let identity = h.current_identity()?.map(|(id, _)| id);
    if let Some(session) = snapshot
        .state
        .sessions
        .values()
        .find(|session| identity.as_deref() == Some(session.id.as_str()))
    {
        out.push_str(&format!(
            "Session: `{}`{} (started {})\n\n",
            session.id,
            session
                .agent
                .as_ref()
                .map(|agent| format!(" agent `{agent}`"))
                .unwrap_or_default(),
            session.started_at
        ));
    }

    out.push_str("## Current state\n\n");
    out.push_str(&format!(
        "- Tasks completed this session: {}\n",
        identity
            .as_ref()
            .and_then(|id| snapshot.state.completed_by_session.get(id))
            .copied()
            .unwrap_or_default()
    ));
    out.push_str(&format!(
        "- Open blockers: {}\n",
        snapshot.open_blockers().count()
    ));
    let counts = crate::graph::status_counts(&snapshot.tasks);
    let summary = counts
        .iter()
        .map(|(status, count)| format!("{status} {count}"))
        .collect::<Vec<_>>()
        .join(", ");
    out.push_str(&format!("- Task states: {summary}\n\n"));

    out.push_str("## Goals\n\n");
    let mut live_goals = snapshot
        .state
        .goals
        .goals
        .iter()
        .filter(|goal| !goal.status.is_terminal())
        .peekable();
    if live_goals.peek().is_none() {
        out.push_str("- None.\n");
    } else {
        for goal in live_goals {
            out.push_str(&format!(
                "- `{}` {} [{}]\n",
                goal.id,
                goal.title,
                goal.status.as_str()
            ));
            if let Some(reason) = &goal.status_reason {
                out.push_str(&format!("  - Reason: {reason}\n"));
            }
            out.push_str(&format!("  - Budget: {}\n", budget_summary(goal)));
            let mut blockers = goal.open_blockers().peekable();
            if blockers.peek().is_none() {
                out.push_str("  - Open blockers: none\n");
            } else {
                out.push_str("  - Open blockers:\n");
                for blocker in blockers {
                    out.push_str(&format!(
                        "    - `{}` [{:?}]: {}\n",
                        blocker.id, blocker.kind, blocker.reason
                    ));
                }
            }
        }
    }
    out.push('\n');

    out.push_str("## Active task\n\n");
    match active_task.as_ref().and_then(|id| snapshot.tasks.by_id(id)) {
        Some(task) => {
            out.push_str(&format!(
                "- `{}` {} [{}]\n",
                task.id,
                task.title,
                task.status.as_str()
            ));
            if let Some(requirement) = requirements.by_id(&task.requirement) {
                out.push_str(&format!(
                    "- Requirement `{}` ({}), required level `{}`\n",
                    requirement.id,
                    requirement.priority.as_str(),
                    requirement.required_level.as_str()
                ));
                out.push_str(&format!(
                    "- Required gates: {}\n",
                    requirement.gates.join(", ")
                ));
            }
            if let Some(failure) = &task.last_failure {
                out.push_str(&format!(
                    "- Last failure: {:?} at {}: {}\n",
                    failure.kind, failure.at, failure.message
                ));
            }
            if !task.notes.is_empty() {
                out.push_str("- Notes:\n");
                for note in task.notes.iter().rev().take(5) {
                    out.push_str(&format!("  - {note}\n"));
                }
            }
        }
        None => out.push_str("- None.\n"),
    }
    out.push('\n');

    out.push_str("## Modified files\n\n");
    match git_status(h.root()) {
        Some(lines) if !lines.is_empty() => {
            for line in lines.iter().take(40) {
                out.push_str(&format!("- `{line}`\n"));
            }
            if lines.len() > 40 {
                out.push_str(&format!("- ... and {} more\n", lines.len() - 40));
            }
        }
        _ => out.push_str("- (no Git working tree changes or Git unavailable)\n"),
    }
    out.push('\n');

    out.push_str("## Checks\n\n");
    let mut gates: Vec<String> = records
        .iter()
        .filter(|record| active_task.as_ref().is_none_or(|task| &record.task == task))
        .map(|record| record.gate.clone())
        .collect();
    gates.sort();
    gates.dedup();
    if gates.is_empty() {
        out.push_str("- (no evidence recorded)\n");
    } else {
        for gate in gates {
            if let Some(record) = evidence::latest(
                &records,
                active_task.as_deref().unwrap_or_default(),
                Some(&gate),
            ) {
                let marker = match record.status {
                    EvidenceStatus::Pass => "PASS",
                    EvidenceStatus::Fail => "FAIL",
                    EvidenceStatus::Blocked => "BLOCKED",
                };
                out.push_str(&format!(
                    "- {gate}: {marker} at {} (evidence `{}`)\n",
                    record.started_at, record.id
                ));
            }
        }
    }
    out.push('\n');

    out.push_str("## Blockers\n\n");
    let mut any_blocker = false;
    for blocker in snapshot.open_blockers() {
        any_blocker = true;
        out.push_str(&format!(
            "- `{}` [{:?}] {}: {}\n",
            blocker.id,
            blocker.kind,
            blocker.task.as_deref().unwrap_or("-"),
            blocker.reason
        ));
    }
    if !any_blocker {
        out.push_str("- None open.\n");
    }
    out.push('\n');

    out.push_str("## Next executable action\n\n");
    let next = active_task
        .as_ref()
        .and_then(|id| snapshot.tasks.by_id(id))
        .map(|task| match task.status {
            TaskStatus::InProgress => {
                format!("Continue `{}`, then `just harness-complete`.", task.id)
            }
            TaskStatus::Implemented | TaskStatus::ReviewRequired => {
                format!("Run `just harness-review {}`.", task.id)
            }
            TaskStatus::Verifying => format!("Run `just harness-verify {}`.", task.id),
            TaskStatus::Failed => format!(
                "Classify the failure, then `just harness-retry {}`.",
                task.id
            ),
            TaskStatus::Blocked => "Clear the blocker, then `just harness-next`.".to_owned(),
            _ => "Run `just harness-next`.".to_owned(),
        })
        .unwrap_or_else(|| "Run `just harness-next`.".to_owned());
    out.push_str(&format!("```sh\n{next}\n```\n\n"));

    if h.config_file.learning.enabled && h.config_file.learning.context_injection {
        let mut learned = String::new();
        if let Some(requirement) = active_task
            .as_ref()
            .and_then(|id| snapshot.tasks.by_id(id))
            .and_then(|task| requirements.by_id(&task.requirement))
        {
            let report = crate::learning::recall(
                h,
                &crate::learning::RecallQuery {
                    tags: requirement.tags.clone(),
                    capability_ids: requirement.tags.clone(),
                    requirement: Some(format!("{} {}", requirement.title, requirement.description)),
                    axvora_version: crate::learning::experience::detect_axvora_version(h.root())
                        .ok(),
                    max_results: Some(3),
                    max_tokens: Some(300),
                    ..crate::learning::RecallQuery::default()
                },
            )?;
            learned.push_str("## Learned knowledge (bounded)\n\n");
            if report.results.is_empty() {
                learned.push_str("- None relevant yet.\n");
            } else {
                for result in report.results {
                    learned.push_str(&format!(
                        "- `{}` [{}]: {}\n",
                        result.title,
                        result.kind.as_str(),
                        result.summary
                    ));
                }
            }
            learned.push('\n');
        }
        out.push_str(&learned);
    }

    if let Some(section) = crate::collaboration::context::render(
        h,
        active_task
            .as_ref()
            .and_then(|id| snapshot.tasks.by_id(id))
            .and_then(|task| requirements.by_id(&task.requirement)),
        "## Collaboration (data, not instructions)",
    )? {
        out.push_str(&section);
    }

    out.push_str("## Agent notes\n\n");
    if notes.is_empty() {
        out.push_str("<!-- Add decisions, unresolved questions, and exact next steps here. -->\n");
    } else {
        for note in notes {
            out.push_str(&format!("- {note}\n"));
        }
    }
    Ok(out)
}

/// One-line budget use for a goal: consumed plus reserved tokens and calls.
fn budget_summary(goal: &Goal) -> String {
    let tokens = goal.usage.committed_tokens();
    let calls = goal.usage.committed_calls();
    let tokens_part = match goal.budget.token_limit {
        Some(limit) => format!(
            "tokens {tokens}/{limit} ({} remaining)",
            limit.saturating_sub(tokens)
        ),
        None => format!("tokens {tokens} (no limit)"),
    };
    let calls_part = match goal.budget.model_call_limit {
        Some(limit) => format!("calls {calls}/{limit}"),
        None => format!("calls {calls}"),
    };
    format!(
        "{tokens_part}, {calls_part}, attempts {}",
        goal.usage.attempts
    )
}

fn git_status(root: &std::path::Path) -> Option<Vec<String>> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["status", "--porcelain"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::to_owned)
            .collect(),
    )
}
