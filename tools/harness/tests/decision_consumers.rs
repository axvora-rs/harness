//! Bounded advisory consumer tests: metadata-only requests and validated reads.
#![allow(clippy::expect_used, clippy::unwrap_used)]
#![cfg(any(feature = "ollama", feature = "unsloth"))]

use axvora_harness::decision::{
    ContextCandidate, DecisionError, LearningCandidate, LearningSignals, SkillCandidate,
    SystemOneAnswer, SystemOneQuestion, SystemOneRequest, SystemOneResponse, SystemOneUsage,
    advisory_scores, context_relevance_request, learning_evaluation_request, learning_signals,
    skill_applicability_request,
};

const MODEL: &str = "laya:421m-typed-decisions-mlx-fp16";

fn noul_response(request: &SystemOneRequest, value: impl Fn(&str) -> f64) -> SystemOneResponse {
    SystemOneResponse {
        model: request.model.clone(),
        answers: request
            .questions
            .keys()
            .map(|name| (name.clone(), SystemOneAnswer::Noul { noul: value(name) }))
            .collect(),
        usage: SystemOneUsage {
            input_tokens: 12,
            output_tokens: 4,
        },
    }
}

fn instructions<'a>(request: &'a SystemOneRequest, name: &str) -> &'a str {
    match &request.questions[name] {
        SystemOneQuestion::Noul { instructions, .. } => instructions,
        other => panic!("expected noul question, got {other:?}"),
    }
}

#[test]
fn skill_request_is_indexed_and_bounded() {
    let long = "x".repeat(5_000);
    let candidates = [SkillCandidate {
        id: "axvora-engineering-standards",
        title: "Engineering standards",
        summary: &long,
    }];
    let request = skill_applicability_request(MODEL, &long, &candidates).expect("valid request");
    assert_eq!(request.questions.len(), 1);
    assert!(request.questions.contains_key("c0"));
    assert_eq!(request.state["kind"], "skill_applicability");
    let text = instructions(&request, "c0");
    assert!(text.len() < long.len());
    assert!(!text.contains(&long));
}

#[test]
fn no_or_too_many_candidates_builds_no_request() {
    assert_eq!(
        skill_applicability_request(MODEL, "task", &[]).unwrap_err(),
        DecisionError::InvalidRequest
    );
    let candidates: Vec<_> = (0..=8)
        .map(|_| SkillCandidate {
            id: "skill",
            title: "Skill",
            summary: "Summary",
        })
        .collect();
    assert_eq!(
        context_relevance_request(
            MODEL,
            "query",
            &candidates
                .iter()
                .map(|candidate| ContextCandidate {
                    id: candidate.id,
                    title: candidate.title,
                    snippet: candidate.summary,
                })
                .collect::<Vec<_>>()
        )
        .unwrap_err(),
        DecisionError::InvalidRequest
    );
}

#[test]
fn cloud_models_are_rejected() {
    let candidates = [SkillCandidate {
        id: "skill",
        title: "Skill",
        summary: "Summary",
    }];
    assert_eq!(
        skill_applicability_request("clef:cloud", "task", &candidates).unwrap_err(),
        DecisionError::CloudModelNotAllowed
    );
}

#[test]
fn context_request_keeps_query_and_hit_identity() {
    let candidates = [ContextCandidate {
        id: "sym:auth:token",
        title: "token",
        snippet: "fn token() -> Token",
    }];
    let request =
        context_relevance_request(MODEL, "resolve auth token", &candidates).expect("valid request");
    assert_eq!(request.state["kind"], "context_relevance");
    let text = instructions(&request, "c0");
    assert!(text.contains("resolve auth token"));
    assert!(text.contains("sym:auth:token"));
    assert!(text.contains("fn token() -> Token"));
}

#[test]
fn advisory_scores_are_returned_in_candidate_order() {
    let candidates = [
        ContextCandidate {
            id: "a",
            title: "A",
            snippet: "first",
        },
        ContextCandidate {
            id: "b",
            title: "B",
            snippet: "second",
        },
    ];
    let request = context_relevance_request(MODEL, "query", &candidates).expect("valid request");
    let response = noul_response(&request, |name| if name == "c0" { 0.8 } else { 0.3 });
    assert_eq!(
        advisory_scores(&request, &response, 2).expect("scores"),
        vec![0.8, 0.3]
    );
}

#[test]
fn advisory_scores_reject_wrong_counts_and_malformed_answers() {
    let candidates = [ContextCandidate {
        id: "a",
        title: "A",
        snippet: "first",
    }];
    let request = context_relevance_request(MODEL, "query", &candidates).expect("valid request");
    let response = noul_response(&request, |_| 0.5);
    assert_eq!(
        advisory_scores(&request, &response, 2).unwrap_err(),
        DecisionError::InvalidRequest
    );
    assert_eq!(
        advisory_scores(&request, &response, 0).unwrap_err(),
        DecisionError::InvalidRequest
    );

    let malformed = noul_response(&request, |_| 1.5);
    assert_eq!(
        advisory_scores(&request, &malformed, 1).unwrap_err(),
        DecisionError::InvalidResponse
    );
}

#[test]
fn learning_request_has_four_questions_per_candidate() {
    let candidates = [
        LearningCandidate {
            id: "KB-1",
            kind: "fact",
            title: "First",
            summary: "One",
        },
        LearningCandidate {
            id: "KB-2",
            kind: "failure_pattern",
            title: "Second",
            summary: "Two",
        },
    ];
    let request =
        learning_evaluation_request(MODEL, "harden the parser", &candidates).expect("request");
    assert_eq!(request.questions.len(), 8);
    assert_eq!(request.state["kind"], "learning_evaluation");
    for name in [
        "c0_relevant",
        "c0_reusable",
        "c0_duplicate",
        "c0_contradiction",
        "c1_relevant",
        "c1_reusable",
        "c1_duplicate",
        "c1_contradiction",
    ] {
        assert!(request.questions.contains_key(name), "missing {name}");
    }
    assert!(instructions(&request, "c1_duplicate").contains("KB-2"));
}

#[test]
fn learning_signals_read_all_four_probabilities() {
    let candidates = [LearningCandidate {
        id: "KB-1",
        kind: "fact",
        title: "First",
        summary: "One",
    }];
    let request =
        learning_evaluation_request(MODEL, "harden the parser", &candidates).expect("request");
    let response = noul_response(&request, |name| match name {
        "c0_relevant" => 0.9,
        "c0_reusable" => 0.7,
        "c0_duplicate" => 0.1,
        _ => 0.2,
    });
    assert_eq!(
        learning_signals(&request, &response, 1).expect("signals"),
        vec![LearningSignals {
            relevant: 0.9,
            reusable: 0.7,
            duplicate: 0.1,
            contradiction: 0.2,
        }]
    );
    assert_eq!(
        learning_signals(&request, &response, 2).unwrap_err(),
        DecisionError::InvalidRequest
    );
}

#[test]
fn learning_request_rejects_oversized_batches() {
    let candidates: Vec<_> = (0..=8)
        .map(|_| LearningCandidate {
            id: "KB",
            kind: "fact",
            title: "Title",
            summary: "Summary",
        })
        .collect();
    assert_eq!(
        learning_evaluation_request(MODEL, "requirement", &candidates).unwrap_err(),
        DecisionError::InvalidRequest
    );
}
