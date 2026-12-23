//! Scope, revision, freshness, and integrity tests for the verified cache.
#![allow(clippy::expect_used, clippy::unwrap_used)]
#![cfg(any(feature = "ollama", feature = "unsloth"))]

use std::{cell::Cell, collections::BTreeMap};

use axvora_harness::decision::{
    DecisionCache, DecisionCacheKey, DecisionCacheRecord, DecisionCacheStore, DecisionError,
    DecisionPolicy, DecisionResolution, DecisionRouter, DecisionSource, MemoryCacheStore,
    SystemOneAnswer, SystemOneQuestion, SystemOneRequest, SystemOneResponse, SystemOneUsage,
    VerifiedCache,
};
use serde_json::json;

const MODEL: &str = "laya:421m-typed-decisions-mlx-fp16";

fn request() -> SystemOneRequest {
    SystemOneRequest {
        model: MODEL.to_owned(),
        state: json!({"task": "review"}),
        questions: BTreeMap::from([(
            "route".to_owned(),
            SystemOneQuestion::Choice {
                instructions: "Which route fits?".to_owned(),
                criteria: BTreeMap::from([
                    ("deterministic".to_owned(), None),
                    ("review".to_owned(), None),
                ]),
            },
        )]),
        keep_alive: None,
    }
}

fn response() -> SystemOneResponse {
    SystemOneResponse {
        model: MODEL.to_owned(),
        answers: BTreeMap::from([(
            "route".to_owned(),
            SystemOneAnswer::Choice {
                choice: "deterministic".to_owned(),
                probabilities: BTreeMap::from([
                    ("deterministic".to_owned(), 0.8),
                    ("review".to_owned(), 0.2),
                ]),
                confidence: 0.9,
            },
        )]),
        usage: SystemOneUsage {
            input_tokens: 10,
            output_tokens: 5,
        },
    }
}

#[test]
fn round_trip_reuses_a_fresh_entry() {
    let mut store = MemoryCacheStore::default();
    {
        let mut cache = VerifiedCache::new(&mut store, "project-a", MODEL, 1, 1_000);
        cache.put(&request(), &response());
        assert_eq!(cache.get(&request()), Some(response()));
    }
    assert_eq!(store.len(), 1);
}

#[test]
fn entries_never_cross_scope_or_revision() {
    let mut store = MemoryCacheStore::default();
    {
        let mut cache = VerifiedCache::new(&mut store, "project-a", MODEL, 1, 1_000);
        cache.put(&request(), &response());
    }
    for (scope, model, revision) in [
        ("project-b", MODEL, 1),
        ("project-a", "laya:other-tag", 1),
        ("project-a", MODEL, 2),
    ] {
        let cache = VerifiedCache::new(&mut store, scope, model, revision, 1_000);
        assert_eq!(cache.get(&request()), None, "{scope}/{model}/{revision}");
    }
}

#[test]
fn stale_or_future_entries_are_not_reused() {
    let mut store = MemoryCacheStore::default();
    {
        let mut cache =
            VerifiedCache::new(&mut store, "project", MODEL, 1, 1_000).with_max_age_secs(10);
        cache.put(&request(), &response());
    }
    let fresh = VerifiedCache::new(&mut store, "project", MODEL, 1, 1_010).with_max_age_secs(10);
    assert!(fresh.get(&request()).is_some());
    let stale = VerifiedCache::new(&mut store, "project", MODEL, 1, 1_011).with_max_age_secs(10);
    assert_eq!(stale.get(&request()), None);
    // Clock skew fails closed.
    let skewed = VerifiedCache::new(&mut store, "project", MODEL, 1, 999).with_max_age_secs(10);
    assert_eq!(skewed.get(&request()), None);
}

#[test]
fn a_different_request_never_matches() {
    let mut store = MemoryCacheStore::default();
    {
        let mut cache = VerifiedCache::new(&mut store, "project", MODEL, 1, 1_000);
        cache.put(&request(), &response());
    }
    let mut other = request();
    other.state = json!({"task": "different"});
    let cache = VerifiedCache::new(&mut store, "project", MODEL, 1, 1_000);
    assert_eq!(cache.get(&other), None);
}

#[derive(Default)]
struct InspectableStore {
    entry: Option<(DecisionCacheKey, DecisionCacheRecord)>,
}

impl DecisionCacheStore for InspectableStore {
    fn load(&self, key: &DecisionCacheKey) -> Option<DecisionCacheRecord> {
        self.entry
            .as_ref()
            .filter(|(stored, _)| stored == key)
            .map(|(_, record)| record.clone())
    }

    fn store(&mut self, key: DecisionCacheKey, record: DecisionCacheRecord) {
        self.entry = Some((key, record));
    }
}

#[test]
fn tampered_response_or_metadata_is_rejected() {
    let mut store = InspectableStore::default();
    {
        let mut cache = VerifiedCache::new(&mut store, "project", MODEL, 1, 1_000);
        cache.put(&request(), &response());
    }

    let mut tampered_response = store.entry.clone();
    if let Some((_, record)) = tampered_response.as_mut() {
        record
            .response
            .answers
            .insert("route".to_owned(), SystemOneAnswer::Noul { noul: 0.99 });
    }
    store.entry = tampered_response;
    let cache = VerifiedCache::new(&mut store, "project", MODEL, 1, 1_000);
    assert_eq!(cache.get(&request()), None);

    store.entry = None;
    {
        let mut cache = VerifiedCache::new(&mut store, "project", MODEL, 1, 1_000);
        cache.put(&request(), &response());
    }
    if let Some((_, record)) = store.entry.as_mut() {
        record.created_at_unix_secs = 1;
    }
    let cache = VerifiedCache::new(&mut store, "project", MODEL, 1, 1_000);
    assert_eq!(cache.get(&request()), None);
}

struct FixedSource {
    response: SystemOneResponse,
    calls: Cell<usize>,
}

impl DecisionSource for FixedSource {
    fn decide(&self, _: &SystemOneRequest) -> Result<SystemOneResponse, DecisionError> {
        self.calls.set(self.calls.get() + 1);
        Ok(self.response.clone())
    }
}

#[test]
fn router_reuses_a_verified_entry_on_the_second_call() {
    let mut store = MemoryCacheStore::default();
    {
        let source = FixedSource {
            response: response(),
            calls: Cell::new(0),
        };
        let mut cache = VerifiedCache::new(&mut store, "project", MODEL, 1, 1_000);
        let mut router =
            DecisionRouter::new(&source, DecisionPolicy::default()).with_cache(&mut cache);
        let first = router.resolve(&request());
        assert!(matches!(first.resolution, DecisionResolution::Model(_)));
        assert_eq!(source.calls.get(), 1);
    }
    {
        let source = FixedSource {
            response: response(),
            calls: Cell::new(0),
        };
        let mut cache = VerifiedCache::new(&mut store, "project", MODEL, 1, 1_000);
        let mut router =
            DecisionRouter::new(&source, DecisionPolicy::default()).with_cache(&mut cache);
        let second = router.resolve(&request());
        assert!(matches!(second.resolution, DecisionResolution::Cached(_)));
        assert_eq!(source.calls.get(), 0);
    }
}
