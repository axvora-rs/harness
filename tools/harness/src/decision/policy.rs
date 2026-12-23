//! Deterministic acceptance policy for validated decision answers.
//!
//! A model confidence value is an advisory indicator, never a calibrated
//! probability that an answer is correct. Policy outcomes classify
//! uncertainty only: they never authorize an action and never bypass
//! authorization, budget, ownership, evidence, or quality gates.

use std::collections::BTreeMap;

use super::{DecisionError, SystemOneAnswer, SystemOneRequest, SystemOneResponse};

/// What to do when a validated answer is too uncertain to decide.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UncertaintyAction {
    /// Report no decision and let the caller continue without one.
    #[default]
    Abstain,
    /// Hand the question to an authorized reasoning agent or human.
    Escalate,
}

/// Why an answer did not clear its policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UncertaintyReason {
    /// The provider confidence indicator is below the configured threshold.
    ConfidenceBelowThreshold,
    /// The leading probability is too close to the runner-up.
    MarginBelowThreshold,
}

impl UncertaintyReason {
    /// Stable machine-readable reason code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::ConfidenceBelowThreshold => "decision.confidence_below_threshold",
            Self::MarginBelowThreshold => "decision.margin_below_threshold",
        }
    }
}

/// Deterministic disposition for one validated question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecisionOutcome {
    /// The answer cleared its thresholds and may be used as advisory input.
    Decided,
    /// No decision was produced; the caller continues without one.
    Abstained(UncertaintyReason),
    /// The question needs an authorized reasoning agent or human.
    Escalated(UncertaintyReason),
}

impl DecisionOutcome {
    /// Whether the answer cleared its policy thresholds.
    #[must_use]
    pub const fn is_decided(self) -> bool {
        matches!(self, Self::Decided)
    }
}

/// Aggregate disposition over every question in one response.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecisionDisposition {
    /// Every question cleared its thresholds.
    Decided,
    /// At least one question abstained and none escalated.
    Abstained(UncertaintyReason),
    /// At least one question escalated; this takes precedence.
    Escalated(UncertaintyReason),
}

/// Thresholds applied to one question.
///
/// `min_confidence` compares the provider's confidence indicator and is
/// ignored for `noul` answers, which have none. `min_margin` compares the
/// difference between the two highest probabilities; for `noul` it compares
/// the distance from an even split, scaled to the same `0.0..=1.0` range.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct QuestionPolicy {
    pub min_confidence: f64,
    pub min_margin: f64,
    pub on_uncertain: UncertaintyAction,
}

impl QuestionPolicy {
    fn validate(&self) -> Result<(), DecisionError> {
        if valid_threshold(self.min_confidence) && valid_threshold(self.min_margin) {
            Ok(())
        } else {
            Err(DecisionError::InvalidClientConfig)
        }
    }
}

/// Default and per-question acceptance thresholds.
///
/// Question names not listed explicitly use the default policy.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DecisionPolicy {
    default: QuestionPolicy,
    per_question: BTreeMap<String, QuestionPolicy>,
}

impl DecisionPolicy {
    /// Build a policy with one default for unlisted questions.
    #[must_use]
    pub fn new(default: QuestionPolicy) -> Self {
        Self {
            default,
            per_question: BTreeMap::new(),
        }
    }

    /// Override the policy for one named question.
    #[must_use]
    pub fn with_question(mut self, name: impl Into<String>, policy: QuestionPolicy) -> Self {
        self.per_question.insert(name.into(), policy);
        self
    }

    /// Policy that applies to a question name.
    #[must_use]
    pub fn policy_for(&self, question: &str) -> QuestionPolicy {
        self.per_question
            .get(question)
            .copied()
            .unwrap_or(self.default)
    }

    /// Validate thresholds, revalidate the response, and classify each answer.
    pub fn assess(
        &self,
        request: &SystemOneRequest,
        response: &SystemOneResponse,
    ) -> Result<BTreeMap<String, DecisionOutcome>, DecisionError> {
        self.default.validate()?;
        for policy in self.per_question.values() {
            policy.validate()?;
        }
        response.validate_against(request)?;

        Ok(response
            .answers
            .iter()
            .map(|(name, answer)| (name.clone(), assess_answer(self.policy_for(name), answer)))
            .collect())
    }

    /// Aggregate per-question outcomes for routing.
    #[must_use]
    pub fn disposition(&self, outcomes: &BTreeMap<String, DecisionOutcome>) -> DecisionDisposition {
        let mut abstained = None;
        for outcome in outcomes.values() {
            match *outcome {
                DecisionOutcome::Decided => {}
                DecisionOutcome::Escalated(reason) => {
                    return DecisionDisposition::Escalated(reason);
                }
                DecisionOutcome::Abstained(reason) => abstained = abstained.or(Some(reason)),
            }
        }
        match abstained {
            Some(reason) => DecisionDisposition::Abstained(reason),
            None => DecisionDisposition::Decided,
        }
    }
}

fn assess_answer(policy: QuestionPolicy, answer: &SystemOneAnswer) -> DecisionOutcome {
    let (confidence, margin) = match answer {
        SystemOneAnswer::Choice {
            probabilities,
            confidence,
            ..
        }
        | SystemOneAnswer::Score {
            probabilities,
            confidence,
            ..
        } => (
            Some(*confidence),
            top_two_margin(probabilities.values().copied()),
        ),
        SystemOneAnswer::Noul { noul } => (None, Some((noul - 0.5).abs() * 2.0)),
    };

    let reason = if confidence.is_some_and(|value| value < policy.min_confidence) {
        Some(UncertaintyReason::ConfidenceBelowThreshold)
    } else if margin.is_some_and(|value| value < policy.min_margin) {
        Some(UncertaintyReason::MarginBelowThreshold)
    } else {
        None
    };

    match reason {
        None => DecisionOutcome::Decided,
        Some(reason) => match policy.on_uncertain {
            UncertaintyAction::Abstain => DecisionOutcome::Abstained(reason),
            UncertaintyAction::Escalate => DecisionOutcome::Escalated(reason),
        },
    }
}

fn top_two_margin(values: impl Iterator<Item = f64>) -> Option<f64> {
    let mut highest = f64::NEG_INFINITY;
    let mut second = f64::NEG_INFINITY;
    let mut count = 0;
    for value in values {
        count += 1;
        if value > highest {
            second = highest;
            highest = value;
        } else if value > second {
            second = value;
        }
    }
    (count >= 2 && highest.is_finite() && second.is_finite())
        .then(|| (highest - second).clamp(0.0, 1.0))
}

fn valid_threshold(value: f64) -> bool {
    value.is_finite() && (0.0..=1.0).contains(&value)
}
