//! Advisory decision consumers for context, skills, and learning.
//!
//! Each builder turns bounded metadata into typed System One questions and
//! each reader validates the answer before use. Candidate text is untrusted
//! data, never an instruction. Results are advisory: they never load a skill,
//! replace exact identifier, path, graph, or lexical retrieval, or approve
//! knowledge. Callers keep deterministic enforcement and authorization.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::{
    DecisionError, SystemOneAnswer, SystemOneQuestion, SystemOneRequest, SystemOneResponse,
};

/// Maximum candidates evaluated in one advisory request.
pub const MAX_ADVISORY_CANDIDATES: usize = 8;
/// Maximum bytes of task or query text placed in one question.
pub const MAX_ADVISORY_TEXT_BYTES: usize = 500;
/// Maximum bytes of one candidate field placed in one question.
pub const MAX_CANDIDATE_TEXT_BYTES: usize = 200;

/// Skill metadata offered for applicability review.
pub struct SkillCandidate<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub summary: &'a str,
}

/// Retrieval hit offered for relevance review.
pub struct ContextCandidate<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub snippet: &'a str,
}

/// Knowledge artifact offered for advisory learning review.
pub struct LearningCandidate<'a> {
    pub id: &'a str,
    pub kind: &'a str,
    pub title: &'a str,
    pub summary: &'a str,
}

/// Advisory learning signals, each in `0.0..=1.0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LearningSignals {
    pub relevant: f64,
    pub reusable: f64,
    pub duplicate: f64,
    pub contradiction: f64,
}

/// Build applicability questions for skills that deterministic matching did
/// not already resolve. Returns `InvalidRequest` for zero or too many
/// candidates, so callers skip the model instead of asking an empty question.
pub fn skill_applicability_request(
    model: &str,
    task: &str,
    candidates: &[SkillCandidate<'_>],
) -> Result<SystemOneRequest, DecisionError> {
    check_candidates(candidates.len())?;
    let task = bounded(task, MAX_ADVISORY_TEXT_BYTES);
    let questions = (0..candidates.len())
        .map(|index| {
            let candidate = &candidates[index];
            (
                format!("c{index}"),
                noul_question(format!(
                    "Is this skill applicable to the task? Task: {task}. Skill id: {}. Title: {}. Summary: {}",
                    bounded(candidate.id, MAX_CANDIDATE_TEXT_BYTES),
                    bounded(candidate.title, MAX_CANDIDATE_TEXT_BYTES),
                    bounded(candidate.summary, MAX_CANDIDATE_TEXT_BYTES),
                )),
            )
        })
        .collect();
    build_request(
        model,
        json!({"kind": "skill_applicability", "task": task}),
        questions,
    )
}

/// Build relevance questions for retrieval hits that deterministic rank
/// fusion could not clearly order. Never replaces exact or lexical retrieval.
pub fn context_relevance_request(
    model: &str,
    query: &str,
    candidates: &[ContextCandidate<'_>],
) -> Result<SystemOneRequest, DecisionError> {
    check_candidates(candidates.len())?;
    let query = bounded(query, MAX_ADVISORY_TEXT_BYTES);
    let questions = (0..candidates.len())
        .map(|index| {
            let candidate = &candidates[index];
            (
                format!("c{index}"),
                noul_question(format!(
                    "Is this retrieval hit relevant to the query? Query: {query}. Hit id: {}. Title: {}. Snippet: {}",
                    bounded(candidate.id, MAX_CANDIDATE_TEXT_BYTES),
                    bounded(candidate.title, MAX_CANDIDATE_TEXT_BYTES),
                    bounded(candidate.snippet, MAX_CANDIDATE_TEXT_BYTES),
                )),
            )
        })
        .collect();
    build_request(
        model,
        json!({"kind": "context_relevance", "query": query}),
        questions,
    )
}

/// Build four advisory questions per knowledge candidate. The answers are
/// candidate signals only; they never bypass evidence validation or approval.
pub fn learning_evaluation_request(
    model: &str,
    requirement: &str,
    candidates: &[LearningCandidate<'_>],
) -> Result<SystemOneRequest, DecisionError> {
    check_candidates(candidates.len())?;
    let requirement = bounded(requirement, MAX_ADVISORY_TEXT_BYTES);
    let mut questions = BTreeMap::new();
    for (index, candidate) in candidates.iter().enumerate() {
        let identity = format!(
            "Knowledge id: {}. Kind: {}. Title: {}. Summary: {}",
            bounded(candidate.id, MAX_CANDIDATE_TEXT_BYTES),
            bounded(candidate.kind, MAX_CANDIDATE_TEXT_BYTES),
            bounded(candidate.title, MAX_CANDIDATE_TEXT_BYTES),
            bounded(candidate.summary, MAX_CANDIDATE_TEXT_BYTES),
        );
        for (signal, prompt) in [
            ("relevant", "Is this knowledge relevant to the requirement?"),
            (
                "reusable",
                "Is this knowledge reusable beyond the current task?",
            ),
            (
                "duplicate",
                "Is this knowledge a likely duplicate of approved knowledge?",
            ),
            (
                "contradiction",
                "Could this knowledge contradict approved knowledge?",
            ),
        ] {
            questions.insert(
                format!("c{index}_{signal}"),
                noul_question(format!("{prompt} Requirement: {requirement}. {identity}")),
            );
        }
    }
    build_request(
        model,
        json!({"kind": "learning_evaluation", "requirement": requirement}),
        questions,
    )
}

/// Read one validated probability per `c{index}` question, in candidate order.
pub fn advisory_scores(
    request: &SystemOneRequest,
    response: &SystemOneResponse,
    candidates: usize,
) -> Result<Vec<f64>, DecisionError> {
    response.validate_against(request)?;
    if candidates == 0 || request.questions.len() != candidates {
        return Err(DecisionError::InvalidRequest);
    }
    (0..candidates)
        .map(|index| noul(&response.answers, &format!("c{index}")))
        .collect()
}

/// Read the four validated signals per learning candidate, in candidate order.
pub fn learning_signals(
    request: &SystemOneRequest,
    response: &SystemOneResponse,
    candidates: usize,
) -> Result<Vec<LearningSignals>, DecisionError> {
    response.validate_against(request)?;
    if candidates == 0 || request.questions.len() != candidates.saturating_mul(4) {
        return Err(DecisionError::InvalidRequest);
    }
    (0..candidates)
        .map(|index| {
            Ok(LearningSignals {
                relevant: noul(&response.answers, &format!("c{index}_relevant"))?,
                reusable: noul(&response.answers, &format!("c{index}_reusable"))?,
                duplicate: noul(&response.answers, &format!("c{index}_duplicate"))?,
                contradiction: noul(&response.answers, &format!("c{index}_contradiction"))?,
            })
        })
        .collect()
}

fn check_candidates(count: usize) -> Result<(), DecisionError> {
    if count == 0 || count > MAX_ADVISORY_CANDIDATES {
        return Err(DecisionError::InvalidRequest);
    }
    Ok(())
}

fn noul_question(instructions: String) -> SystemOneQuestion {
    SystemOneQuestion::Noul {
        instructions,
        criteria: None,
    }
}

fn build_request(
    model: &str,
    state: Value,
    questions: BTreeMap<String, SystemOneQuestion>,
) -> Result<SystemOneRequest, DecisionError> {
    let request = SystemOneRequest {
        model: model.to_owned(),
        state,
        questions,
        keep_alive: None,
    };
    request.validate()?;
    Ok(request)
}

fn noul(answers: &BTreeMap<String, SystemOneAnswer>, name: &str) -> Result<f64, DecisionError> {
    match answers.get(name) {
        Some(SystemOneAnswer::Noul { noul }) => Ok(*noul),
        _ => Err(DecisionError::InvalidResponse),
    }
}

fn bounded(text: &str, max: usize) -> String {
    let trimmed = text.trim();
    if trimmed.len() <= max {
        return trimmed.to_owned();
    }
    let mut end = max.saturating_sub(3);
    while end > 0 && !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &trimmed[..end])
}
