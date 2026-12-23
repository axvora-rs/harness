//! Deterministic-first routing tests using injected fakes.
#![allow(clippy::expect_used, clippy::unwrap_used)]
#![cfg(any(feature = "ollama", feature = "unsloth"))]

use std::{cell::Cell, collections::BTreeMap};

use axvora_harness::decision::{
    DecisionCache, DecisionError, DecisionPolicy, DecisionResolution, DecisionRouter,
    DecisionSource, DeterministicRules, QuestionPolicy, SystemOneAnswer, SystemOneQuestion,
    SystemOneRequest, SystemOneResponse, SystemOneUsage, UncertaintyAction, UncertaintyReason,
};
use serde_json::json;

fn request() -> SystemOneRequest {
    SystemOneRequest {
        model: "laya:421m-typed-decisions-mlx-fp16".to_owned(),
        state: json!({"task": "review"}),
        questions: BTreeMap::from([
            (
                "route".to_owned(),
                SystemOneQuestion::Choice {
                    instructions: "Which route fits?".to_owned(),
                    criteria: BTreeMap::from([
                        ("deterministic".to_owned(), None),
                        ("review".to_owned(), None),
                    ]),
                },
            ),
            (
                "sensitive".to_owned(),
                SystemOneQuestion::Noul {
                    instructions: "Does this contain private data?".to_owned(),
                    criteria: None,
                },
            ),
        ]),
        keep_alive: None,
    }
}

fn response() -> SystemOneResponse {
    SystemOneResponse {
        model: "laya:421m-typed-decisions-mlx-fp16".to_owned(),
        answers: BTreeMap::from([
            (
                "route".to_owned(),
                SystemOneAnswer::Choice {
                    choice: "deterministic".to_owned(),
                    probabilities: BTreeMap::from([
                        ("deterministic".to_owned(), 0.8),
                        ("review".to_owned(), 0.2),
                    ]),
                    confidence: 0.9,
                },
            ),
            ("sensitive".to_owned(), SystemOneAnswer::Noul { noul: 0.2 }),
        ]),
        usage: SystemOneUsage {
            input_tokens: 10,
            output_tokens: 5,
        },
    }
}

fn invalid_response() -> SystemOneResponse {
    let mut invalid = response();
    invalid.answers.insert(
        "route".to_owned(),
        SystemOneAnswer::Choice {
            choice: "missing".to_owned(),
            probabilities: BTreeMap::from([("deterministic".to_owned(), 0.5)]),
            confidence: 2.0,
        },
    );
    invalid
}

struct FixedSource {
    result: Result<SystemOneResponse, DecisionError>,
    calls: Cell<usize>,
}

impl FixedSource {
    fn ok(response: SystemOneResponse) -> Self {
        Self {
            result: Ok(response),
            calls: Cell::new(0),
        }
    }

    fn failing(error: DecisionError) -> Self {
        Self {
            result: Err(error),
            calls: Cell::new(0),
        }
    }
}

impl DecisionSource for FixedSource {
    fn decide(&self, _: &SystemOneRequest) -> Result<SystemOneResponse, DecisionError> {
        self.calls.set(self.calls.get() + 1);
        self.result.clone()
    }
}

struct FixedRules {
    result: Result<Option<SystemOneResponse>, DecisionError>,
}

impl DeterministicRules for FixedRules {
    fn decide(&self, _: &SystemOneRequest) -> Result<Option<SystemOneResponse>, DecisionError> {
        self.result.clone()
    }
}

#[derive(Default)]
struct MemoryCache {
    entries: BTreeMap<String, SystemOneResponse>,
    puts: usize,
}

impl MemoryCache {
    fn with(response: SystemOneResponse) -> Self {
        let mut cache = Self::default();
        cache.entries.insert(key(&request()), response);
        cache
    }
}

fn key(request: &SystemOneRequest) -> String {
    serde_json::to_string(request).expect("serializable request")
}

impl DecisionCache for MemoryCache {
    fn get(&self, request: &SystemOneRequest) -> Option<SystemOneResponse> {
        self.entries.get(&key(request)).cloned()
    }

    fn put(&mut self, request: &SystemOneRequest, response: &SystemOneResponse) {
        self.puts += 1;
        self.entries.insert(key(request), response.clone());
    }
}

#[test]
fn deterministic_rules_short_circuit_the_model() {
    let rules = FixedRules {
        result: Ok(Some(response())),
    };
    let source = FixedSource::ok(response());
    let resolved = DecisionRouter::new(&source, DecisionPolicy::default())
        .with_rules(&rules)
        .resolve(&request());
    assert!(matches!(
        resolved.resolution,
        DecisionResolution::Deterministic(_)
    ));
    assert_eq!(source.calls.get(), 0);
}

#[test]
fn invalid_rule_output_fails_closed() {
    let rules = FixedRules {
        result: Ok(Some(invalid_response())),
    };
    let source = FixedSource::ok(response());
    let resolved = DecisionRouter::new(&source, DecisionPolicy::default())
        .with_rules(&rules)
        .resolve(&request());
    assert_eq!(
        resolved.resolution,
        DecisionResolution::Failed(DecisionError::InvalidResponse)
    );
    assert_eq!(source.calls.get(), 0);
}

#[test]
fn rule_error_is_reported_without_fallback() {
    let rules = FixedRules {
        result: Err(DecisionError::Transport),
    };
    let source = FixedSource::ok(response());
    let resolved = DecisionRouter::new(&source, DecisionPolicy::default())
        .with_rules(&rules)
        .resolve(&request());
    assert_eq!(
        resolved.resolution,
        DecisionResolution::Failed(DecisionError::Transport)
    );
    assert_eq!(source.calls.get(), 0);
}

#[test]
fn cached_answer_is_reused_without_a_model_call() {
    let source = FixedSource::ok(response());
    let mut cache = MemoryCache::with(response());
    let resolved = DecisionRouter::new(&source, DecisionPolicy::default())
        .with_cache(&mut cache)
        .resolve(&request());
    assert!(matches!(resolved.resolution, DecisionResolution::Cached(_)));
    assert_eq!(source.calls.get(), 0);
}

#[test]
fn poisoned_cache_entry_is_ignored_and_replaced() {
    let source = FixedSource::ok(response());
    let mut cache = MemoryCache::with(invalid_response());
    let resolved = DecisionRouter::new(&source, DecisionPolicy::default())
        .with_cache(&mut cache)
        .resolve(&request());
    assert!(matches!(resolved.resolution, DecisionResolution::Model(_)));
    assert_eq!(source.calls.get(), 1);
    assert_eq!(cache.puts, 1);
}

#[test]
fn uncertain_model_answer_is_not_cached() {
    let policy = DecisionPolicy::new(QuestionPolicy {
        min_confidence: 0.95,
        ..QuestionPolicy::default()
    });
    let source = FixedSource::ok(response());
    let mut cache = MemoryCache::default();
    let resolved = DecisionRouter::new(&source, policy)
        .with_cache(&mut cache)
        .resolve(&request());
    assert_eq!(
        resolved.resolution,
        DecisionResolution::Abstained {
            reason: UncertaintyReason::ConfidenceBelowThreshold
        }
    );
    assert_eq!(cache.puts, 0);
}

#[test]
fn uncertain_model_answer_escalates_when_configured() {
    let policy = DecisionPolicy::new(QuestionPolicy {
        min_confidence: 0.95,
        on_uncertain: UncertaintyAction::Escalate,
        ..QuestionPolicy::default()
    });
    let source = FixedSource::ok(response());
    let resolved = DecisionRouter::new(&source, policy).resolve(&request());
    assert_eq!(
        resolved.resolution,
        DecisionResolution::Escalated {
            reason: UncertaintyReason::ConfidenceBelowThreshold
        }
    );
}

#[test]
fn provider_error_is_returned_without_fallback() {
    let source = FixedSource::failing(DecisionError::HttpStatus(500));
    let resolved = DecisionRouter::new(&source, DecisionPolicy::default()).resolve(&request());
    assert_eq!(
        resolved.resolution,
        DecisionResolution::Failed(DecisionError::HttpStatus(500))
    );
}

#[test]
fn invalid_request_is_rejected_before_any_stage() {
    let mut invalid = request();
    invalid.questions.clear();
    let source = FixedSource::ok(response());
    let resolved = DecisionRouter::new(&source, DecisionPolicy::default()).resolve(&invalid);
    assert_eq!(
        resolved.resolution,
        DecisionResolution::Failed(DecisionError::InvalidRequest)
    );
    assert_eq!(source.calls.get(), 0);
}
