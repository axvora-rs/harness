// Test code uses expect()/unwrap() for concise fixture setup.
#![allow(clippy::expect_used, clippy::unwrap_used)]

//! End-to-end goal engine invariants: persistence, shared budget accounting,
//! continuation gating, pause fencing, duplicate events, stagnation, stale
//! completion, and native-authority conflicts.

mod support;

use std::fs;
use std::sync::Barrier;

use axvora_harness::error::HarnessError;
use axvora_harness::goal::{self, Continuation, CreateRequest, StopReason};
use axvora_harness::model::{GoalStatus, UsageBasis};
use axvora_harness::{store, tasks};

const REQUIREMENTS: &str = r#"
schema = 1

[[requirements]]
id = "REQ-A"
title = "A"
gates = ["unit"]
implementation = ["src/a.rs"]
"#;

const GATES: &str = r#"
schema = 1

[[gates]]
id = "unit"
command = ["true"]
level = "unit"
required = true
"#;

fn project() -> (tempfile::TempDir, store::Harness) {
    project_with_config("")
}

fn project_with_config(extra: &str) -> (tempfile::TempDir, store::Harness) {
    let directory = tempfile::tempdir().expect("temp dir");
    store::init(directory.path()).expect("init");
    fs::write(
        directory.path().join(".harness/requirements.toml"),
        REQUIREMENTS,
    )
    .expect("requirements");
    fs::write(directory.path().join(".harness/quality-gates.toml"), GATES).expect("gates");
    if !extra.is_empty() {
        let path = directory.path().join(".harness/config.toml");
        let base = fs::read_to_string(&path).expect("config");
        let mut value: toml::Value = toml::from_str(&base).expect("valid config");
        let goals = value
            .get_mut("goals")
            .and_then(|goals| goals.as_table_mut())
            .expect("goals table");
        goals.insert(
            "continuation_authority".to_owned(),
            toml::Value::String(extra.trim().trim_matches('"').to_owned()),
        );
        fs::write(&path, toml::to_string_pretty(&value).expect("config")).expect("config");
    }
    let h = store::Harness::open(directory.path()).expect("open");
    tasks::sync(&h).expect("sync");
    (directory, h)
}

fn simple_goal(h: &store::Harness, token_limit: Option<u64>) -> String {
    goal::create(
        h,
        CreateRequest {
            title: "Test goal".to_owned(),
            objective: "Verify REQ-A".to_owned(),
            requirements: vec!["REQ-A".to_owned()],
            acceptance: Vec::new(),
            repositories: Vec::new(),
            paths: Vec::new(),
            token_limit,
            model_call_limit: None,
            attempt_limit: None,
            duration_limit_secs: None,
        },
    )
    .expect("goal")
    .id
}

fn active_goal(h: &store::Harness, token_limit: Option<u64>) -> String {
    let id = simple_goal(h, token_limit);
    goal::activate(h, &id, "user", Some("approved")).expect("activate");
    id
}

#[path = "goal_engine/leases.rs"]
mod leases;

#[path = "goal_engine/execution.rs"]
mod execution;

#[path = "goal_engine/review.rs"]
mod review;
