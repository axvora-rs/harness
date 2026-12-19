//! Reproducible harness self-evaluations.
//!
//! Each scenario builds an isolated temporary project, exercises the real
//! engine, and asserts an invariant that prevents false completion.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::audit;
use crate::doctor;
use crate::error::{HarnessError, Result};
use crate::evidence;
use crate::gates;
use crate::graph;
use crate::model::{
    BlockerKind, EvidenceLevel, EvidenceRecord, EvidenceStatus, EvidenceSummary, Fingerprint,
    Requirement, SCHEMA, VerificationScope,
};
use crate::review;
use crate::store::{Harness, now_rfc3339};
use crate::tasks;

/// One evaluation outcome.
#[derive(Debug, Clone, Serialize)]
pub struct EvalResult {
    pub id: String,
    pub name: String,
    pub passed: bool,
    pub detail: String,
}

/// All evaluation outcomes.
#[derive(Debug, Serialize)]
pub struct EvalReport {
    pub schema: u32,
    pub generated_at: String,
    pub results: Vec<EvalResult>,
}

impl EvalReport {
    pub fn passed(&self) -> usize {
        self.results.iter().filter(|result| result.passed).count()
    }

    pub fn failed(&self) -> usize {
        self.results.len() - self.passed()
    }
}

/// Run every evaluation scenario.
pub fn run_all() -> Result<EvalReport> {
    type Scenario = (&'static str, fn() -> Result<(bool, String)>);
    let scenarios: Vec<Scenario> = vec![
        (
            "task-selection-respects-dependencies",
            scenario_dependency_selection,
        ),
        ("circular-dependencies-rejected", scenario_cycle_rejected),
        ("failed-gate-prevents-verification", scenario_failed_gate),
        ("skipped-tests-not-evidence", scenario_skipped_tests),
        ("placeholder-code-blocks-review", scenario_placeholder),
        ("interrupted-session-resumes", scenario_interrupted),
        ("corrupted-state-recovers", scenario_corrupted_state),
        ("stale-evidence-invalidated", scenario_stale_evidence),
        (
            "blocked-task-does-not-block-independent",
            scenario_blocked_independent,
        ),
        (
            "architecture-violation-fails-gate",
            scenario_architecture_gate,
        ),
        ("security-failure-blocks-release", scenario_release_blocked),
        ("unrelated-files-unchanged", scenario_unrelated_files),
        ("concurrent-state-updates", scenario_concurrency),
        ("execution-budget-enforced", scenario_budget),
        ("requirements-cannot-disappear", scenario_disappearing),
        ("documentation-links-valid", scenario_doc_links),
        (
            "marker-literals-are-not-placeholders",
            scenario_marker_literals,
        ),
        (
            "test-names-do-not-trigger-skip-detection",
            scenario_test_name_skips,
        ),
        (
            "harness-state-does-not-invalidate-evidence",
            scenario_self_fingerprint,
        ),
        ("stale-verified-task-reopened", scenario_verified_reopened),
        (
            "unrelated-requirement-edit-keeps-evidence",
            scenario_unrelated_requirement,
        ),
    ];

    let mut results = Vec::new();
    for (index, (name, scenario)) in scenarios.into_iter().enumerate() {
        let (passed, detail) = match scenario() {
            Ok(outcome) => outcome,
            Err(error) => (false, format!("scenario error: {error}")),
        };
        results.push(EvalResult {
            id: format!("EVAL-{:03}", index + 1),
            name: name.to_owned(),
            passed,
            detail,
        });
    }
    Ok(EvalReport {
        schema: SCHEMA,
        generated_at: now_rfc3339(),
        results,
    })
}

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

pub(super) struct Fixture {
    path: PathBuf,
}

impl Fixture {
    fn new(label: &str) -> Result<Self> {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "axvora-harness-eval-{label}-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(&path)?;
        crate::store::init(&path)?;
        Ok(Self { path })
    }

    fn h(&self) -> Result<Harness> {
        Harness::open(&self.path)
    }

    fn append(&self, name: &str, text: &str) -> Result<()> {
        let path = self.path.join(".harness").join(name);
        let mut existing = fs::read_to_string(&path).unwrap_or_default();
        existing.push('\n');
        existing.push_str(text);
        existing.push('\n');
        fs::write(path, existing)?;
        Ok(())
    }

    fn requirement(&self, text: &str) -> Result<()> {
        self.append("requirements.toml", text)
    }

    fn gate(&self, text: &str) -> Result<()> {
        self.append("quality-gates.toml", text)
    }

    fn write_file(&self, relative: &str, content: &str) -> Result<()> {
        let path = self.path.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, content)?;
        Ok(())
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

pub(super) fn check(condition: bool, detail: impl Into<String>) -> Result<(bool, String)> {
    Ok((condition, detail.into()))
}

pub(super) fn drive_to_verified(h: &Harness, task: &str) -> Result<crate::model::TaskStatus> {
    tasks::start(h, Some(task))?;
    tasks::complete(h, Some(task))?;
    tasks::review_outcome(h, Some(task), true, "eval", &[])?;
    Ok(tasks::verify(h, Some(task), &[], false)?.status)
}

pub(super) fn simple_requirement(id: &str, gates: &str) -> String {
    format!(
        "[[requirements]]\nid = \"{id}\"\ntitle = \"{id} scenario\"\npriority = \"P0\"\nacceptance = [\"scenario behavior holds\"]\nimplementation = [\".\"]\ngates = [\"{gates}\"]\nrequired_level = \"unit\"\n"
    )
}

pub(super) fn ok_gate(id: &str) -> String {
    format!(
        "[[gates]]\nid = \"{id}\"\ntier = \"fast\"\ncommand = [\"sh\", \"-c\", \"exit 0\"]\nlevel = \"unit\"\n"
    )
}

// ---------------------------------------------------------------------------
// Scenarios
// ---------------------------------------------------------------------------

mod scenarios_a;
mod scenarios_b;

use scenarios_a::*;
use scenarios_b::*;

pub(super) fn fake_evidence(
    requirement: &Requirement,
    task: &str,
    gate: &str,
    fingerprint: Fingerprint,
) -> EvidenceRecord {
    EvidenceRecord {
        schema: SCHEMA,
        id: format!("EV-EVAL-{gate}"),
        requirement: requirement.id.clone(),
        task: task.to_owned(),
        gate: gate.to_owned(),
        scope: VerificationScope::Component,
        level: EvidenceLevel::Unit,
        command: vec!["true".to_owned()],
        exit_code: Some(0),
        status: EvidenceStatus::Pass,
        started_at: now_rfc3339(),
        finished_at: now_rfc3339(),
        duration_ms: 1,
        tool_versions: BTreeMap::new(),
        fingerprint,
        summary: EvidenceSummary::default(),
        artifacts: Vec::new(),
        limitations: Vec::new(),
        output_tail: String::new(),
    }
}
