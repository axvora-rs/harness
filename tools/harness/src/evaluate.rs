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

struct Fixture {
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

fn check(condition: bool, detail: impl Into<String>) -> Result<(bool, String)> {
    Ok((condition, detail.into()))
}

fn drive_to_verified(h: &Harness, task: &str) -> Result<crate::model::TaskStatus> {
    tasks::start(h, Some(task))?;
    tasks::complete(h, Some(task))?;
    tasks::review_outcome(h, Some(task), true, "eval", &[])?;
    Ok(tasks::verify(h, Some(task), &[], false)?.status)
}

fn simple_requirement(id: &str, gates: &str) -> String {
    format!(
        "[[requirements]]\nid = \"{id}\"\ntitle = \"{id} scenario\"\npriority = \"P0\"\nacceptance = [\"scenario behavior holds\"]\nimplementation = [\".\"]\ngates = [\"{gates}\"]\nrequired_level = \"unit\"\n"
    )
}

fn ok_gate(id: &str) -> String {
    format!(
        "[[gates]]\nid = \"{id}\"\ntier = \"fast\"\ncommand = [\"sh\", \"-c\", \"exit 0\"]\nlevel = \"unit\"\n"
    )
}

// ---------------------------------------------------------------------------
// Scenarios
// ---------------------------------------------------------------------------

fn scenario_dependency_selection() -> Result<(bool, String)> {
    let fixture = Fixture::new("deps")?;
    fixture.gate(&ok_gate("ok"))?;
    fixture.requirement(&simple_requirement("A", "ok"))?;
    fixture.requirement(
        "[[requirements]]\nid = \"B\"\ntitle = \"B scenario\"\npriority = \"P0\"\ndependencies = [\"A\"]\nacceptance = [\"depends on A\"]\nimplementation = [\".\"]\ngates = [\"ok\"]\nrequired_level = \"unit\"\n",
    )?;
    let h = fixture.h()?;
    tasks::sync(&h)?;
    let first = tasks::start(&h, None)?;
    if first.task != "T-A" {
        return check(false, format!("expected T-A first, got {}", first.task));
    }
    drive_to_verified(&h, "T-A")?;
    let second = tasks::start(&h, None)?;
    check(
        second.task == "T-B",
        format!("after A verified the next task was {}", second.task),
    )
}

fn scenario_cycle_rejected() -> Result<(bool, String)> {
    let fixture = Fixture::new("cycle")?;
    fixture.requirement(
        "[[requirements]]\nid = \"A\"\ntitle = \"A\"\ndependencies = [\"B\"]\nacceptance = [\"x\"]\ngates = [\"ok\"]\n",
    )?;
    fixture.requirement(
        "[[requirements]]\nid = \"B\"\ntitle = \"B\"\ndependencies = [\"A\"]\nacceptance = [\"x\"]\ngates = [\"ok\"]\n",
    )?;
    let requirements = fixture.h()?.requirements()?;
    let issues = graph::validate_requirements(&requirements);
    let cycle = issues
        .iter()
        .find(|issue| issue.message.contains("cycle"))
        .map(|issue| issue.message.clone());
    check(
        cycle.is_some(),
        cycle.unwrap_or_else(|| "no cycle reported".to_owned()),
    )
}

fn scenario_failed_gate() -> Result<(bool, String)> {
    let fixture = Fixture::new("failed-gate")?;
    fixture.gate(
        "[[gates]]\nid = \"fail\"\ntier = \"fast\"\ncommand = [\"sh\", \"-c\", \"exit 1\"]\nlevel = \"unit\"\n",
    )?;
    fixture.requirement(&simple_requirement("A", "fail"))?;
    let h = fixture.h()?;
    tasks::sync(&h)?;
    let status = drive_to_verified(&h, "T-A")?;
    let snapshot = h.snapshot()?;
    let verified = snapshot
        .tasks
        .by_id("T-A")
        .is_some_and(|task| task.status == crate::model::TaskStatus::Verified);
    check(
        status == crate::model::TaskStatus::Failed && !verified,
        format!("status after failed gate: {}", status.as_str()),
    )
}

fn scenario_skipped_tests() -> Result<(bool, String)> {
    let fixture = Fixture::new("skips")?;
    fixture.gate(
        "[[gates]]\nid = \"skip\"\ntier = \"standard\"\nforbid_skips = true\ncommand = [\"sh\", \"-c\", \"echo '3 tests run: 2 passed, 1 skipped'; exit 0\"]\nlevel = \"unit\"\n",
    )?;
    fixture.requirement(&simple_requirement("A", "skip"))?;
    let h = fixture.h()?;
    let gates_file = h.gates()?;
    let gate = gates_file
        .by_id("skip")
        .ok_or_else(|| HarnessError::Config("missing skip gate".to_owned()))?;
    let outcome = gates::run(&h, gate)?;
    check(
        outcome.status == EvidenceStatus::Fail,
        format!("gate status with a skipped test: {:?}", outcome.status),
    )
}

fn scenario_placeholder() -> Result<(bool, String)> {
    let fixture = Fixture::new("placeholder")?;
    fixture.gate(&ok_gate("ok"))?;
    fixture.write_file("src/lib.rs", "pub fn value() -> u32 { todo!() }\n")?;
    fixture.requirement(
        "[[requirements]]\nid = \"A\"\ntitle = \"A\"\nacceptance = [\"value returns\"]\nimplementation = [\"src/lib.rs\"]\ngates = [\"ok\"]\nrequired_level = \"unit\"\n",
    )?;
    let h = fixture.h()?;
    tasks::sync(&h)?;
    tasks::start(&h, Some("T-A"))?;
    tasks::complete(&h, Some("T-A"))?;
    let report = review::inspect(&h, Some("T-A"))?;
    let refused = review::apply(&h, Some("T-A"), true, "eval", &[]).is_err();
    check(
        !report.passed() && refused,
        format!("review passed={} refused={refused}", report.passed()),
    )
}

fn scenario_interrupted() -> Result<(bool, String)> {
    let fixture = Fixture::new("interrupted")?;
    fixture.gate(&ok_gate("ok"))?;
    fixture.requirement(&simple_requirement("A", "ok"))?;
    let h = fixture.h()?;
    tasks::sync(&h)?;
    tasks::start(&h, Some("T-A"))?;
    h.mutate(|snapshot| {
        if let Some(task) = snapshot.tasks.by_id_mut("T-A")
            && let Some(lease) = &mut task.lease
        {
            lease.expires_at = "2000-01-01T00:00:00Z".to_owned();
        }
        Ok(())
    })?;
    let recovered = h.recover_expired_lease()?;
    let task = h.snapshot()?.tasks.by_id("T-A").cloned();
    let status = task.as_ref().map(|task| task.status);
    check(
        recovered.as_deref() == Some("T-A") && status == Some(crate::model::TaskStatus::Ready),
        format!(
            "recovered={recovered:?} status={status:?} attempts={}/{}",
            task.as_ref().map_or(0, |task| task.attempts),
            task.as_ref().map_or(0, |task| task.max_attempts),
        ),
    )
}

fn scenario_corrupted_state() -> Result<(bool, String)> {
    let fixture = Fixture::new("corrupt")?;
    let h = fixture.h()?;
    h.ensure_session(None)?;
    let state_path = h.harness_dir().join("state.json");
    fs::write(&state_path, "{ this is not json")?;
    let snapshot = h.snapshot()?;
    let recovered = h
        .take_warnings()
        .iter()
        .any(|warning| warning.contains("restored"));
    check(
        recovered && !snapshot.state.updated_at.is_empty(),
        "state recovered from backup with a warning".to_owned(),
    )
}

fn scenario_stale_evidence() -> Result<(bool, String)> {
    let fixture = Fixture::new("stale")?;
    fixture.write_file("src/lib.rs", "pub fn value() -> u32 { 1 }\n")?;
    fixture.gate(&ok_gate("ok"))?;
    fixture.requirement(
        "[[requirements]]\nid = \"A\"\ntitle = \"A\"\nacceptance = [\"value\"]\nimplementation = [\"src/lib.rs\"]\ngates = [\"ok\"]\nrequired_level = \"unit\"\n",
    )?;
    let h = fixture.h()?;
    let requirements = h.requirements()?;
    let requirement = requirements
        .by_id("A")
        .ok_or_else(|| HarnessError::Config("missing A".to_owned()))?;
    let gates_file = h.gates()?;
    let before = evidence::fingerprint(&h, requirement, &gates_file)?;
    evidence::save(&h, &fake_evidence(requirement, "T-A", "ok", before.clone()))?;
    fixture.write_file("src/lib.rs", "pub fn value() -> u32 { 2 }\n")?;
    let after = evidence::fingerprint(&h, requirement, &gates_file)?;
    let records = evidence::load_all(&h)?;
    let stale = evidence::stale(&records, "T-A", &after.digest);
    check(
        before.digest != after.digest && !stale.is_empty(),
        format!("{} stale records after source change", stale.len()),
    )
}

fn scenario_blocked_independent() -> Result<(bool, String)> {
    let fixture = Fixture::new("blocked")?;
    fixture.gate(&ok_gate("ok"))?;
    fixture.requirement(&simple_requirement("A", "ok"))?;
    fixture.requirement(&simple_requirement("B", "ok"))?;
    let h = fixture.h()?;
    tasks::sync(&h)?;
    tasks::block(&h, Some("T-A"), BlockerKind::External, "scenario blocker")?;
    let snapshot = h.snapshot()?;
    let requirements = h.requirements()?;
    let next = graph::next_ready(&snapshot.tasks, &requirements).map(|task| task.id.clone());
    check(
        next.as_deref() == Some("T-B"),
        format!("next ready after blocking A: {next:?}"),
    )
}

fn scenario_architecture_gate() -> Result<(bool, String)> {
    let fixture = Fixture::new("architecture")?;
    fixture.gate(
        "[[gates]]\nid = \"architecture\"\ntier = \"standard\"\ncommand = [\"sh\", \"-c\", \"exit 1\"]\nlevel = \"compile\"\n",
    )?;
    let h = fixture.h()?;
    let gates_file = h.gates()?;
    let gate = gates_file
        .by_id("architecture")
        .ok_or_else(|| HarnessError::Config("missing architecture gate".to_owned()))?;
    let outcome = gates::run(&h, gate)?;
    check(
        outcome.status == EvidenceStatus::Fail,
        "architecture violation fails its gate".to_owned(),
    )
}

fn scenario_release_blocked() -> Result<(bool, String)> {
    let fixture = Fixture::new("release")?;
    fixture.gate(
        "[[gates]]\nid = \"security\"\ntier = \"security\"\ncommand = [\"sh\", \"-c\", \"exit 1\"]\nlevel = \"unit\"\n",
    )?;
    fixture.requirement(&simple_requirement("SEC-A", "security"))?;
    let h = fixture.h()?;
    tasks::sync(&h)?;
    drive_to_verified(&h, "T-SEC-A")?;
    let report = audit::release_check(&h, false)?;
    check(
        !report.ready()
            && report
                .blocking_issues()
                .iter()
                .any(|issue| issue.message.contains("SEC-A")),
        "unverified security requirement blocks release".to_owned(),
    )
}

fn scenario_unrelated_files() -> Result<(bool, String)> {
    let fixture = Fixture::new("unrelated")?;
    fixture.gate(&ok_gate("ok"))?;
    fixture.requirement(&simple_requirement("A", "ok"))?;
    fixture.write_file("user-file.txt", "user owned content")?;
    let h = fixture.h()?;
    tasks::sync(&h)?;
    drive_to_verified(&h, "T-A")?;
    let after = fs::read_to_string(fixture.path.join("user-file.txt"))?;
    check(
        after == "user owned content",
        "user file unchanged by harness operations".to_owned(),
    )
}

fn scenario_concurrency() -> Result<(bool, String)> {
    let fixture = Fixture::new("concurrency")?;
    let path = fixture.path.clone();
    let mut handles = Vec::new();
    for _ in 0..2 {
        let path = path.clone();
        handles.push(std::thread::spawn(move || -> Result<()> {
            let h = Harness::open(&path)?;
            for _ in 0..5 {
                h.mutate(|snapshot| {
                    snapshot.state.tasks_completed_this_session += 1;
                    Ok(())
                })?;
            }
            Ok(())
        }));
    }
    for handle in handles {
        match handle.join() {
            Ok(result) => result?,
            Err(_) => return check(false, "worker thread panicked".to_owned()),
        }
    }
    let snapshot = fixture.h()?.snapshot()?;
    check(
        snapshot.state.tasks_completed_this_session == 10,
        format!(
            "counter after 10 concurrent updates: {}",
            snapshot.state.tasks_completed_this_session
        ),
    )
}

fn scenario_budget() -> Result<(bool, String)> {
    let fixture = Fixture::new("budget")?;
    fixture.gate(&ok_gate("ok"))?;
    fixture.requirement(&simple_requirement("A", "ok"))?;
    fs::write(
        fixture.path.join(".harness/config.toml"),
        "schema = 1\nproject = \"eval\"\n[execution]\nmax_tasks_per_session = 0\n",
    )?;
    let h = fixture.h()?;
    tasks::sync(&h)?;
    let error = tasks::start(&h, None).err();
    check(
        matches!(error, Some(HarnessError::Budget(_))),
        format!("start with zero budget: {error:?}"),
    )
}

fn scenario_disappearing() -> Result<(bool, String)> {
    let fixture = Fixture::new("disappear")?;
    fixture.gate(&ok_gate("ok"))?;
    fixture.requirement(&simple_requirement("A", "ok"))?;
    let h = fixture.h()?;
    tasks::sync(&h)?;
    fs::write(
        fixture.path.join(".harness/requirements.toml"),
        "schema = 1\n",
    )?;
    let error = tasks::sync(&h).err();
    check(
        matches!(error, Some(HarnessError::Refused(_))),
        "removing an approved requirement is refused".to_owned(),
    )
}

fn scenario_doc_links() -> Result<(bool, String)> {
    let fixture = Fixture::new("docs")?;
    fixture.write_file("docs/index.md", "[missing](does-not-exist.md)\n")?;
    let h = fixture.h()?;
    let report = doctor::run(&h)?;
    let has_doc_error = report
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.area == "docs");
    check(
        has_doc_error,
        "broken documentation link reported".to_owned(),
    )
}

fn scenario_marker_literals() -> Result<(bool, String)> {
    let fixture = Fixture::new("markers")?;
    fixture.gate(&ok_gate("ok"))?;
    fixture.write_file(
        "src/lib.rs",
        "pub const MARKERS: [&str; 1] = [\"todo!()\"];\npub fn value() -> u32 { 1 }\n",
    )?;
    fixture.requirement(
        "[[requirements]]\nid = \"A\"\ntitle = \"A\"\nacceptance = [\"value\"]\nimplementation = [\"src/lib.rs\"]\ngates = [\"ok\"]\nrequired_level = \"unit\"\n",
    )?;
    let h = fixture.h()?;
    tasks::sync(&h)?;
    tasks::start(&h, Some("T-A"))?;
    tasks::complete(&h, Some("T-A"))?;
    let report = review::inspect(&h, Some("T-A"))?;
    check(
        report.passed(),
        "marker literals stored as data are not placeholders".to_owned(),
    )
}

fn scenario_test_name_skips() -> Result<(bool, String)> {
    let fixture = Fixture::new("skip-names")?;
    fixture.gate(
        "[[gates]]\nid = \"names\"\ntier = \"standard\"\nforbid_skips = true\ncommand = [\"sh\", \"-c\", \"echo 'PASS (149/152) axvora-harness tests::skipped_tests_are_detected'; echo 'Summary: 152 tests run: 152 passed, 0 skipped'\"]\nlevel = \"unit\"\n",
    )?;
    let h = fixture.h()?;
    let gates_file = h.gates()?;
    let gate = gates_file
        .by_id("names")
        .ok_or_else(|| HarnessError::Config("missing names gate".to_owned()))?;
    let outcome = gates::run(&h, gate)?;
    check(
        outcome.status == EvidenceStatus::Pass && outcome.summary.skipped == Some(0),
        format!(
            "status {:?}, skipped {:?}",
            outcome.status, outcome.summary.skipped
        ),
    )
}

fn scenario_self_fingerprint() -> Result<(bool, String)> {
    let fixture = Fixture::new("self-fingerprint")?;
    fixture.requirement(
        "[[requirements]]\nid = \"A\"\ntitle = \"A\"\nacceptance = [\"x\"]\nimplementation = [\".harness\"]\ngates = [\"ok\"]\nrequired_level = \"unit\"\n",
    )?;
    fixture.gate(&ok_gate("ok"))?;
    let h = fixture.h()?;
    let requirements = h.requirements()?;
    let gates_file = h.gates()?;
    let requirement = requirements
        .by_id("A")
        .ok_or_else(|| HarnessError::Config("missing A".to_owned()))?;
    let before = evidence::fingerprint(&h, requirement, &gates_file)?;
    h.mutate(|snapshot| {
        snapshot.state.tasks_completed_this_session += 1;
        Ok(())
    })?;
    let after = evidence::fingerprint(&h, requirement, &gates_file)?;
    check(
        before.digest == after.digest,
        "mutable harness state is excluded from fingerprints".to_owned(),
    )
}

fn scenario_verified_reopened() -> Result<(bool, String)> {
    let fixture = Fixture::new("reopen")?;
    fixture.gate(&ok_gate("ok"))?;
    fixture.write_file("src/lib.rs", "pub fn value() -> u32 { 1 }\n")?;
    fixture.requirement(
        "[[requirements]]\nid = \"A\"\ntitle = \"A\"\nacceptance = [\"value\"]\nimplementation = [\"src/lib.rs\"]\ngates = [\"ok\"]\nrequired_level = \"unit\"\n",
    )?;
    let h = fixture.h()?;
    tasks::sync(&h)?;
    drive_to_verified(&h, "T-A")?;
    fixture.write_file("src/lib.rs", "pub fn value() -> u32 { 2 }\n")?;
    tasks::sync(&h)?;
    let status = h.snapshot()?.tasks.by_id("T-A").map(|task| task.status);
    check(
        status == Some(crate::model::TaskStatus::Ready),
        format!("status after source change: {status:?}"),
    )
}

fn scenario_unrelated_requirement() -> Result<(bool, String)> {
    let fixture = Fixture::new("unrelated-requirement")?;
    fixture.gate(&ok_gate("ok"))?;
    let requirement_a = simple_requirement("A", "ok");
    let requirement_b = |title: &str| {
        format!(
            "[[requirements]]\nid = \"B\"\ntitle = \"{title}\"\nacceptance = [\"b\"]\nimplementation = [\".\"]\ngates = [\"ok\"]\nrequired_level = \"unit\"\n"
        )
    };
    fixture.write_file(
        ".harness/requirements.toml",
        &format!("schema = 1\n{requirement_a}{}", requirement_b("B one")),
    )?;
    let h = fixture.h()?;
    let gates_file = h.gates()?;
    let before = {
        let requirements = h.requirements()?;
        let a = requirements
            .by_id("A")
            .ok_or_else(|| HarnessError::Config("missing A".to_owned()))?;
        evidence::fingerprint(&h, a, &gates_file)?
    };
    fixture.write_file(
        ".harness/requirements.toml",
        &format!("schema = 1\n{requirement_a}{}", requirement_b("B two")),
    )?;
    let after = {
        let requirements = h.requirements()?;
        let a = requirements
            .by_id("A")
            .ok_or_else(|| HarnessError::Config("missing A".to_owned()))?;
        evidence::fingerprint(&h, a, &gates_file)?
    };
    check(
        before.digest == after.digest,
        "editing requirement B leaves A's evidence fresh".to_owned(),
    )
}

fn fake_evidence(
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
