//! System One request/response contract and its inherent validation.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::validate::validate_answer;
use super::{
    DecisionError, MAX_CHOICE_OPTIONS, MAX_LOCAL_REQUEST_BYTES, MAX_QUESTION_NAME_BYTES,
    MAX_QUESTIONS, MAX_SCORE_LEVELS,
};
use crate::model_id::is_cloud_ollama_model;

/// A request to `/v1/systemone`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SystemOneRequest {
    /// Name of an installed decision model, such as a Laya model tag.
    pub model: String,
    /// Task metadata used as input. Treat this value as untrusted data.
    pub state: Value,
    /// Named, typed questions answered in one request.
    pub questions: BTreeMap<String, SystemOneQuestion>,
    /// Ollama keep-alive duration, in the native API's string-or-number form.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_alive: Option<Value>,
}

impl SystemOneRequest {
    /// Validate names, criteria, and the bounded local request size.
    pub fn validate(&self) -> Result<(), DecisionError> {
        if is_cloud_ollama_model(&self.model) {
            return Err(DecisionError::CloudModelNotAllowed);
        }
        if self.model.trim().is_empty()
            || !valid_state(&self.state)
            || !valid_keep_alive(&self.keep_alive)
        {
            return Err(DecisionError::InvalidRequest);
        }
        if self.questions.is_empty() || self.questions.len() > MAX_QUESTIONS {
            return Err(DecisionError::InvalidRequest);
        }

        for (name, question) in &self.questions {
            if name.is_empty()
                || name.len() > MAX_QUESTION_NAME_BYTES
                || !name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
            {
                return Err(DecisionError::InvalidQuestionName);
            }
            question.validate()?;
        }

        let body = serde_json::to_vec(self).map_err(|_| DecisionError::InvalidRequest)?;
        if body.len() > MAX_LOCAL_REQUEST_BYTES {
            return Err(DecisionError::RequestTooLarge);
        }
        Ok(())
    }
}

/// One System One question. Criteria descriptions are data, never instructions.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SystemOneQuestion {
    /// Select one criterion key. This client accepts between 2 and 255 options;
    /// the actual limit depends on the selected model.
    Choice {
        instructions: String,
        criteria: BTreeMap<String, Option<String>>,
    },
    /// Score the probability of true. The answer is a probability, not a bool.
    Noul {
        instructions: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        criteria: Option<NoulCriteria>,
    },
    /// Return the expected zero-based score for ordered criteria.
    Score {
        instructions: String,
        criteria: Vec<String>,
    },
}

impl SystemOneQuestion {
    fn validate(&self) -> Result<(), DecisionError> {
        match self {
            Self::Choice {
                instructions,
                criteria,
            } => {
                if instructions.trim().is_empty()
                    || !(2..=MAX_CHOICE_OPTIONS).contains(&criteria.len())
                    || criteria
                        .iter()
                        .any(|(key, value)| key.trim().is_empty() || value.as_deref() == Some(""))
                {
                    return Err(DecisionError::InvalidQuestion);
                }
            }
            Self::Noul { instructions, .. } => {
                if instructions.trim().is_empty() {
                    return Err(DecisionError::InvalidQuestion);
                }
            }
            Self::Score {
                instructions,
                criteria,
            } => {
                if instructions.trim().is_empty()
                    || !(2..=MAX_SCORE_LEVELS).contains(&criteria.len())
                    || criteria.iter().any(|criterion| criterion.trim().is_empty())
                {
                    return Err(DecisionError::InvalidQuestion);
                }
            }
        }
        Ok(())
    }
}

/// Optional true/false descriptions for a `noul` question.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct NoulCriteria {
    #[serde(rename = "false", skip_serializing_if = "Option::is_none")]
    pub false_: Option<String>,
    #[serde(rename = "true", skip_serializing_if = "Option::is_none")]
    pub true_: Option<String>,
}

/// Typed result returned for one named question.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SystemOneAnswer {
    /// The highest-probability key and its candidate distribution.
    Choice {
        /// The highest-probability criterion key; ties follow request option order.
        choice: String,
        /// Probabilities normalized over all criteria.
        probabilities: BTreeMap<String, f64>,
        /// Bounded model confidence indicator, not a calibrated correctness probability.
        confidence: f64,
    },
    /// Probability that the proposition is true, in the inclusive range 0–1.
    Noul { noul: f64 },
    /// Expected zero-based score and the distribution over its levels.
    Score {
        score: f64,
        legend: BTreeMap<String, String>,
        probabilities: BTreeMap<String, f64>,
        /// Bounded model confidence indicator, not a calibrated correctness probability.
        confidence: f64,
    },
}

/// Token usage reported by Ollama for this decision request.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SystemOneUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
}

/// Response from `/v1/systemone`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SystemOneResponse {
    pub model: String,
    pub answers: BTreeMap<String, SystemOneAnswer>,
    pub usage: SystemOneUsage,
}

impl SystemOneResponse {
    /// Reject incomplete, mismatched, non-finite, or out-of-range model output.
    pub fn validate_against(&self, request: &SystemOneRequest) -> Result<(), DecisionError> {
        request.validate()?;
        if self.model != request.model || self.answers.len() != request.questions.len() {
            return Err(DecisionError::InvalidResponse);
        }

        for (name, question) in &request.questions {
            let Some(answer) = self.answers.get(name) else {
                return Err(DecisionError::InvalidResponse);
            };
            validate_answer(question, answer)?;
        }

        if self
            .answers
            .keys()
            .any(|name| !request.questions.contains_key(name))
        {
            return Err(DecisionError::InvalidResponse);
        }
        Ok(())
    }
}

fn valid_state(state: &Value) -> bool {
    match state {
        Value::String(value) => !value.trim().is_empty(),
        Value::Object(_) | Value::Array(_) => true,
        Value::Null | Value::Bool(_) | Value::Number(_) => false,
    }
}

fn valid_keep_alive(keep_alive: &Option<Value>) -> bool {
    match keep_alive {
        None => true,
        Some(Value::String(value)) => !value.trim().is_empty(),
        Some(Value::Number(_)) => true,
        Some(Value::Null | Value::Bool(_) | Value::Array(_) | Value::Object(_)) => false,
    }
}
