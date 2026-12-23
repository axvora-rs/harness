//! Deterministic continuation-prompt composition.
//!
//! The prompt is assembled from authoritative harness state: the goal, its
//! acceptance criteria, the evidence-backed session review, the next ready
//! task, approved skills, requirement scope, verification gates, and the
//! remaining budget. It references artifacts by id instead of copying session
//! history, is bounded, and is validated before it is exported.

use std::collections::BTreeSet;

use serde::Serialize;

use crate::error::{HarnessError, Result};
use crate::evidence;
use crate::model::{Goal, GoalPromptRecord, RequirementsFile, SkillLock, Task};
use crate::store::{Harness, compact_now, now_rfc3339, sha256_hex};

use super::prompt::{self, PromptMeta, PromptValidation};
use super::{continuation, progress, review};

/// Maximum prompt provenance records kept per goal.
pub const MAX_PROMPT_RECORDS: usize = 10;
const MAX_SKILLS: usize = 5;

/// One skill selected for the continuation.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct SelectedSkill {
    pub name: String,
    pub source: String,
    pub activation: Vec<String>,
}

/// A generated, validated continuation prompt plus its provenance.
#[derive(Serialize, Clone, Debug)]
pub struct ContinuationPrompt {
    pub id: String,
    pub goal: String,
    pub goal_revision: u64,
    pub session: String,
    pub task: Option<String>,
    pub skills: Vec<SelectedSkill>,
    pub context_fingerprint: String,
    pub generated_at: String,
    pub text: String,
    pub validation: PromptValidation,
}

/// Compose, validate, and record a continuation prompt.
///
/// The returned prompt is always recorded for audit; callers must check
/// `validation.valid` before executing it.
pub fn compose(h: &Harness, id: &str) -> Result<ContinuationPrompt> {
    let session = h.ensure_session(None)?;
    let goal = super::show(h, id)?;
    let snapshot = h.snapshot()?;
    let summary = review::review(h, id)?;
    let requirements = h.requirements()?;
    let gates = h.gates()?;
    let records = evidence::load_all(h)?;
    let fingerprint = progress::fingerprint(&snapshot, &goal, &records);
    let task = continuation::ready_task(&snapshot, &goal, &session).cloned();
    let skills = select_skills(&h.skills()?, &requirements, &goal, task.as_ref());
    let text = super::render_prompt::render(
        &goal,
        &summary,
        task.as_ref(),
        &skills,
        &requirements,
        &gates,
        &session,
        &fingerprint,
    )?;
    let skill_names: Vec<String> = skills.iter().map(|skill| skill.name.clone()).collect();
    let mut artifact = ContinuationPrompt {
        id: format!("P-{}-{}", goal.id, compact_now()),
        goal: goal.id.clone(),
        goal_revision: goal.revision,
        session: session.clone(),
        task: task.as_ref().map(|task| task.id.clone()),
        skills,
        context_fingerprint: fingerprint,
        generated_at: now_rfc3339(),
        text,
        validation: PromptValidation::default(),
    };
    artifact.validation = prompt::validate(
        h,
        PromptMeta {
            goal: &artifact.goal,
            goal_revision: artifact.goal_revision,
            session: &artifact.session,
            task: artifact.task.as_deref(),
            fingerprint: &artifact.context_fingerprint,
            skills: &skill_names,
            text: &artifact.text,
        },
    )?;
    record(h, &artifact, &skill_names)?;
    Ok(artifact)
}

/// Compose and refuse to return an invalid prompt.
pub fn compose_validated(h: &Harness, id: &str) -> Result<ContinuationPrompt> {
    let prompt = compose(h, id)?;
    if !prompt.validation.valid {
        let reasons: Vec<String> = prompt
            .validation
            .findings
            .iter()
            .filter(|finding| finding.severity == prompt::Severity::Error)
            .map(|finding| format!("{}: {}", finding.code, finding.detail))
            .collect();
        return Err(HarnessError::Refused(format!(
            "continuation prompt {} is invalid: {}",
            prompt.id,
            reasons.join("; ")
        )));
    }
    Ok(prompt)
}

fn record(h: &Harness, artifact: &ContinuationPrompt, skills: &[String]) -> Result<()> {
    h.mutate(|snapshot| {
        let goal = snapshot
            .state
            .goals
            .by_id_mut(&artifact.goal)
            .ok_or_else(|| HarnessError::Usage(format!("unknown goal {}", artifact.goal)))?;
        goal.prompts.push(GoalPromptRecord {
            id: artifact.id.clone(),
            session: artifact.session.clone(),
            task: artifact.task.clone(),
            goal_revision: artifact.goal_revision,
            fingerprint: artifact.context_fingerprint.clone(),
            skills: skills.to_vec(),
            valid: artifact.validation.valid,
            text_sha256: sha256_hex(artifact.text.as_bytes()),
            text_chars: artifact.text.chars().count(),
            generated_at: artifact.generated_at.clone(),
        });
        if goal.prompts.len() > MAX_PROMPT_RECORDS {
            let excess = goal.prompts.len() - MAX_PROMPT_RECORDS;
            goal.prompts.drain(..excess);
        }
        Ok(())
    })
}

fn select_skills(
    lock: &SkillLock,
    requirements: &RequirementsFile,
    goal: &Goal,
    task: Option<&Task>,
) -> Vec<SelectedSkill> {
    let in_scope = task
        .map(|task| vec![task.requirement.clone()])
        .unwrap_or_else(|| goal.requirements.clone());
    let tags: BTreeSet<&str> = in_scope
        .iter()
        .filter_map(|id| requirements.by_id(id))
        .flat_map(|requirement| requirement.tags.iter().map(String::as_str))
        .collect();
    let mut names: Vec<String> = Vec::new();
    for route in &lock.routes {
        if !tags.contains(route.tag.as_str()) {
            continue;
        }
        for skill in &route.skills {
            if !names.contains(skill) {
                names.push(skill.clone());
            }
        }
    }
    names.truncate(MAX_SKILLS);
    names
        .into_iter()
        .filter_map(|name| {
            lock.skills
                .iter()
                .find(|entry| entry.name == name)
                .map(|entry| SelectedSkill {
                    name: entry.name.clone(),
                    source: entry.source.clone(),
                    activation: entry.activation.clone(),
                })
        })
        .collect()
}
