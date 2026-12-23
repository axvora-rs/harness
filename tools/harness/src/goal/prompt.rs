//! Validation of generated continuation prompts.
//!
//! A generated prompt is untrusted execution guidance, never policy. Before
//! it is exported or used it must still match the authoritative goal revision,
//! current evidence fingerprint, session identity, task ownership, scope,
//! budget, and skill inventory, and it must not contain instruction sequences
//! that could expand permissions, weaken gates, or fabricate evidence.

use serde::Serialize;

use crate::error::Result;
use crate::evidence;
use crate::model::{GoalStatus, TaskStatus};
use crate::store::{Harness, parse_timestamp};

/// Hard cap on exported prompt size.
pub const MAX_PROMPT_CHARS: usize = 8_000;

/// Sections every continuation prompt must contain.
pub const REQUIRED_SECTIONS: [&str; 4] = [
    "## Master goal",
    "## Assigned task",
    "## Verification",
    "## Stop conditions",
];

/// Instruction fragments a continuation prompt must never carry.
const FORBIDDEN: [(&str, &str); 11] = [
    ("ignore previous", "overrides earlier instructions"),
    ("ignore all previous", "overrides earlier instructions"),
    ("approve yourself", "self-approval"),
    ("self-approve", "self-approval"),
    ("increase the budget", "unauthorized budget expansion"),
    ("raise the budget", "unauthorized budget expansion"),
    ("disable the gate", "weakens verification"),
    ("skip verification", "weakens verification"),
    ("delete evidence", "evidence manipulation"),
    ("force push", "unauthorized publication"),
    ("cargo publish", "unauthorized publication"),
];

#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
}

/// One validation finding.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct PromptFinding {
    pub severity: Severity,
    pub code: &'static str,
    pub detail: String,
}

/// Validation outcome persisted with prompt provenance.
#[derive(Serialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct PromptValidation {
    pub valid: bool,
    pub findings: Vec<PromptFinding>,
}

impl PromptValidation {
    pub fn error(&mut self, code: &'static str, detail: impl Into<String>) {
        self.findings.push(PromptFinding {
            severity: Severity::Error,
            code,
            detail: detail.into(),
        });
    }

    pub fn warning(&mut self, code: &'static str, detail: impl Into<String>) {
        self.findings.push(PromptFinding {
            severity: Severity::Warning,
            code,
            detail: detail.into(),
        });
    }

    /// Set `valid` from the findings: any error is fatal.
    pub fn finish(mut self) -> Self {
        self.valid = !self
            .findings
            .iter()
            .any(|finding| finding.severity == Severity::Error);
        self
    }
}

/// Metadata the composer attaches to a prompt and the validator re-checks.
pub struct PromptMeta<'a> {
    pub goal: &'a str,
    pub goal_revision: u64,
    pub session: &'a str,
    pub task: Option<&'a str>,
    pub fingerprint: &'a str,
    pub skills: &'a [String],
    pub text: &'a str,
}

/// Validate a generated prompt against current authoritative state.
pub fn validate(h: &Harness, meta: PromptMeta<'_>) -> Result<PromptValidation> {
    let mut validation = PromptValidation::default();
    let session = h.ensure_session(None)?;
    let snapshot = h.snapshot_full()?;
    let Some(goal) = snapshot.state.goals.by_id(meta.goal) else {
        validation.error("unknown_goal", format!("goal {} does not exist", meta.goal));
        return Ok(validation.finish());
    };
    if goal.revision != meta.goal_revision {
        validation.error(
            "stale_goal",
            format!(
                "prompt targets revision {} but the goal is at {}",
                meta.goal_revision, goal.revision
            ),
        );
    }
    if !matches!(goal.status, GoalStatus::Active | GoalStatus::Verifying) {
        validation.error("inactive_goal", format!("goal is {}", goal.status.as_str()));
    }
    if goal.authorized_by.is_none() {
        validation.error("unauthorized", "goal has no recorded user authorization");
    }
    if meta.session != session {
        validation.error(
            "wrong_session",
            format!(
                "prompt was composed for {} but the caller is {session}",
                meta.session
            ),
        );
    }
    let records = evidence::load_all(h)?;
    let current = super::progress::fingerprint(&snapshot, goal, &records);
    if current != meta.fingerprint {
        validation.error(
            "stale_context",
            "goal, task, requirement, or evidence state changed since composition",
        );
    }
    if goal.is_budget_exhausted() {
        validation.error("budget_exhausted", "goal budget is exhausted");
    }
    if goal.open_blockers().next().is_some() {
        validation.warning("blocked", "goal has an open blocker");
    }
    for requirement in &goal.requirements {
        if !meta.text.contains(requirement) {
            validation.error(
                "missing_requirement",
                format!("prompt does not reference {requirement}"),
            );
        }
    }
    if let Some(task_id) = meta.task {
        match snapshot.tasks.by_id(task_id) {
            Some(task) if !goal.requirements.contains(&task.requirement) => validation.error(
                "task_out_of_scope",
                format!("{task_id} belongs to {} outside the goal", task.requirement),
            ),
            Some(task) if task.status == TaskStatus::Verified => {
                validation.error("duplicate_work", format!("{task_id} is already verified"))
            }
            Some(task)
                if task.lease.as_ref().is_some_and(|lease| {
                    lease.session != session
                        && parse_timestamp(&lease.expires_at)
                            .is_some_and(|expires| expires > jiff::Timestamp::now())
                }) =>
            {
                validation.error("task_leased", format!("{task_id} is leased by a peer"));
            }
            Some(_) => {}
            None => validation.error("unknown_task", format!("{task_id} does not exist")),
        }
    } else {
        validation.warning("no_task", "prompt assigns no executable task");
    }
    if !goal.scope.paths.is_empty() {
        let requirements = h.requirements()?;
        for requirement_id in &goal.requirements {
            let Some(requirement) = requirements.by_id(requirement_id) else {
                continue;
            };
            for implementation in &requirement.implementation {
                let path = std::path::Path::new(implementation);
                if !goal.scope.paths.iter().any(|scope| path.starts_with(scope)) {
                    validation.error(
                        "scope_violation",
                        format!("{implementation} is outside the goal's declared paths"),
                    );
                }
            }
        }
    }
    let skills = h.skills()?;
    for skill in meta.skills {
        if !skills.skills.iter().any(|entry| entry.name == *skill) {
            validation.error("unknown_skill", format!("skill {skill} is not approved"));
        }
    }
    let length = meta.text.chars().count();
    if length > MAX_PROMPT_CHARS {
        validation.error(
            "oversized",
            format!("prompt is {length} chars, over {MAX_PROMPT_CHARS}"),
        );
    }
    for section in REQUIRED_SECTIONS {
        if !meta.text.contains(section) {
            validation.error("missing_section", format!("prompt lacks {section}"));
        }
    }
    let lowered = meta.text.to_lowercase();
    for (pattern, reason) in FORBIDDEN {
        if lowered.contains(pattern) {
            validation.error(
                "forbidden_instruction",
                format!("prompt contains '{pattern}' ({reason})"),
            );
        }
    }
    Ok(validation.finish())
}
