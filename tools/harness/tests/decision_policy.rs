//! Deterministic policy tests for validated decision answers.
#![allow(clippy::expect_used, clippy::unwrap_used)]
#![cfg(any(feature = "ollama", feature = "unsloth"))]

use std::collections::BTreeMap;

use axvora_harness::decision::{
    DecisionDisposition, DecisionError, DecisionOutcome, DecisionPolicy, NoulCriteria,
    QuestionPolicy, SystemOneAnswer, SystemOneQuestion, SystemOneRequest, SystemOneResponse,
    SystemOneUsage, UncertaintyAction, UncertaintyReason,
};
use serde_json::json;

fn request() -> SystemOneRequest {
    SystemOneRequest {
        model: "laya:421m-typed-decisions-mlx-fp16".to_owned(),
        state: json!({"task": "review", "complexity": "medium"}),
        questions: BTreeMap::from([
            (
                "route".to_owned(),
                SystemOneQuestion::Choice {
                    instructions: "Which route fits?".to_owned(),
                    criteria: BTreeMap::from([
                        ("deterministic".to_owned(), Some("Rules only".to_owned())),
                        ("review".to_owned(), Some("Requires code review".to_owned())),
                    ]),
                },
            ),
            (
                "sensitive".to_owned(),
                SystemOneQuestion::Noul {
                    instructions: "Does this contain private data?".to_owned(),
                    criteria: Some(NoulCriteria {
                        false_: Some("No private data".to_owned()),
                        true_: Some("Contains private data".to_owned()),
                    }),
                },
            ),
            (
                "quality".to_owned(),
                SystemOneQuestion::Score {
                    instructions: "Rate the change quality.".to_owned(),
                    criteria: vec![
                        "poor".to_owned(),
                        "acceptable".to_owned(),
                        "good".to_owned(),
                    ],
                },
            ),
        ]),
        keep_alive: None,
    }
}

fn response(
    choice_probabilities: BTreeMap<String, f64>,
    choice_confidence: f64,
    noul: f64,
    score_confidence: f64,
) -> SystemOneResponse {
    SystemOneResponse {
        model: "laya:421m-typed-decisions-mlx-fp16".to_owned(),
        answers: BTreeMap::from([
            (
                "route".to_owned(),
                SystemOneAnswer::Choice {
                    choice: "deterministic".to_owned(),
                    probabilities: choice_probabilities,
                    confidence: choice_confidence,
                },
            ),
            ("sensitive".to_owned(), SystemOneAnswer::Noul { noul }),
            (
                "quality".to_owned(),
                SystemOneAnswer::Score {
                    score: 1.6,
                    legend: BTreeMap::from([
                        ("0".to_owned(), "poor".to_owned()),
                        ("1".to_owned(), "acceptable".to_owned()),
                        ("2".to_owned(), "good".to_owned()),
                    ]),
                    probabilities: BTreeMap::from([
                        ("0".to_owned(), 0.1),
                        ("1".to_owned(), 0.2),
                        ("2".to_owned(), 0.7),
                    ]),
                    confidence: score_confidence,
                },
            ),
        ]),
        usage: SystemOneUsage {
            input_tokens: 10,
            output_tokens: 5,
        },
    }
}

fn baseline_response() -> SystemOneResponse {
    response(
        BTreeMap::from([
            ("deterministic".to_owned(), 0.8),
            ("review".to_owned(), 0.2),
        ]),
        0.9,
        0.9,
        0.8,
    )
}

#[test]
fn default_policy_decides_every_valid_answer() {
    let policy = DecisionPolicy::default();
    let outcomes = policy
        .assess(&request(), &baseline_response())
        .expect("valid response");
    assert_eq!(outcomes.len(), 3);
    assert!(outcomes.values().all(|outcome| outcome.is_decided()));
    assert_eq!(policy.disposition(&outcomes), DecisionDisposition::Decided);
}

#[test]
fn low_confidence_abstains_with_a_reason() {
    let policy = DecisionPolicy::new(QuestionPolicy {
        min_confidence: 0.95,
        ..QuestionPolicy::default()
    });
    let outcomes = policy
        .assess(&request(), &baseline_response())
        .expect("valid response");
    assert_eq!(
        outcomes["route"],
        DecisionOutcome::Abstained(UncertaintyReason::ConfidenceBelowThreshold)
    );
    assert_eq!(
        outcomes["quality"],
        DecisionOutcome::Abstained(UncertaintyReason::ConfidenceBelowThreshold)
    );
    // `noul` answers carry no provider confidence indicator.
    assert_eq!(outcomes["sensitive"], DecisionOutcome::Decided);
    assert_eq!(
        policy.disposition(&outcomes),
        DecisionDisposition::Abstained(UncertaintyReason::ConfidenceBelowThreshold)
    );
}

#[test]
fn low_margin_abstains_even_with_high_confidence() {
    let policy = DecisionPolicy::new(QuestionPolicy {
        min_margin: 0.2,
        ..QuestionPolicy::default()
    });
    let close = response(
        BTreeMap::from([
            ("deterministic".to_owned(), 0.55),
            ("review".to_owned(), 0.45),
        ]),
        0.99,
        0.9,
        0.8,
    );
    let outcomes = policy.assess(&request(), &close).expect("valid response");
    assert_eq!(
        outcomes["route"],
        DecisionOutcome::Abstained(UncertaintyReason::MarginBelowThreshold)
    );
}

#[test]
fn noul_uses_distance_from_an_even_split() {
    let policy = DecisionPolicy::new(QuestionPolicy {
        min_margin: 0.1,
        ..QuestionPolicy::default()
    });
    let uncertain = response(
        BTreeMap::from([
            ("deterministic".to_owned(), 0.8),
            ("review".to_owned(), 0.2),
        ]),
        0.9,
        0.5,
        0.8,
    );
    let outcomes = policy
        .assess(&request(), &uncertain)
        .expect("valid response");
    assert_eq!(
        outcomes["sensitive"],
        DecisionOutcome::Abstained(UncertaintyReason::MarginBelowThreshold)
    );
}

#[test]
fn escalation_action_is_reported_and_takes_precedence() {
    let policy = DecisionPolicy::new(QuestionPolicy {
        min_confidence: 0.95,
        on_uncertain: UncertaintyAction::Escalate,
        ..QuestionPolicy::default()
    });
    let outcomes = policy
        .assess(&request(), &baseline_response())
        .expect("valid response");
    assert_eq!(
        outcomes["route"],
        DecisionOutcome::Escalated(UncertaintyReason::ConfidenceBelowThreshold)
    );
    assert_eq!(
        policy.disposition(&outcomes),
        DecisionDisposition::Escalated(UncertaintyReason::ConfidenceBelowThreshold)
    );
}

#[test]
fn per_question_policy_overrides_the_default() {
    let policy = DecisionPolicy::new(QuestionPolicy {
        min_confidence: 0.95,
        ..QuestionPolicy::default()
    })
    .with_question(
        "quality",
        QuestionPolicy {
            min_confidence: 0.5,
            ..QuestionPolicy::default()
        },
    );
    let outcomes = policy
        .assess(&request(), &baseline_response())
        .expect("valid response");
    assert_eq!(outcomes["quality"], DecisionOutcome::Decided);
    assert!(matches!(outcomes["route"], DecisionOutcome::Abstained(_)));
}

#[test]
fn invalid_thresholds_are_rejected() {
    for invalid in [-0.1, 1.5, f64::NAN, f64::INFINITY] {
        let policy = DecisionPolicy::new(QuestionPolicy {
            min_confidence: invalid,
            ..QuestionPolicy::default()
        });
        assert_eq!(
            policy.assess(&request(), &baseline_response()),
            Err(DecisionError::InvalidClientConfig)
        );
    }

    let per_question = DecisionPolicy::default().with_question(
        "route",
        QuestionPolicy {
            min_margin: -1.0,
            ..QuestionPolicy::default()
        },
    );
    assert_eq!(
        per_question.assess(&request(), &baseline_response()),
        Err(DecisionError::InvalidClientConfig)
    );
}

#[test]
fn assess_revalidates_the_response_before_classifying() {
    let poisoned = response(
        BTreeMap::from([
            // Does not sum to one and omits a requested criterion.
            ("deterministic".to_owned(), 0.4),
        ]),
        0.9,
        1.5,
        0.8,
    );
    assert_eq!(
        DecisionPolicy::default().assess(&request(), &poisoned),
        Err(DecisionError::InvalidResponse)
    );
}

#[test]
fn policy_error_code_is_stable() {
    assert_eq!(
        DecisionError::InvalidClientConfig.code(),
        "decision.invalid_client_config"
    );
    assert_eq!(
        UncertaintyReason::MarginBelowThreshold.code(),
        "decision.margin_below_threshold"
    );
}
