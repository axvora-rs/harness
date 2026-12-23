use super::*;

pub(super) fn scenario_release_blocked() -> Result<(bool, String)> {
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

pub(super) fn scenario_unrelated_files() -> Result<(bool, String)> {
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

pub(super) fn scenario_concurrency() -> Result<(bool, String)> {
    let fixture = Fixture::new("concurrency")?;
    let path = fixture.path.clone();
    let mut handles = Vec::new();
    for _ in 0..2 {
        let path = path.clone();
        handles.push(std::thread::spawn(move || -> Result<()> {
            let h = Harness::open(&path)?;
            for _ in 0..5 {
                h.mutate_full(|snapshot| {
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
    let snapshot = fixture.h()?.snapshot_full()?;
    check(
        snapshot.state.tasks_completed_this_session == 10,
        format!(
            "counter after 10 concurrent updates: {}",
            snapshot.state.tasks_completed_this_session
        ),
    )
}

pub(super) fn scenario_budget() -> Result<(bool, String)> {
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

pub(super) fn scenario_disappearing() -> Result<(bool, String)> {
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

pub(super) fn scenario_doc_links() -> Result<(bool, String)> {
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

pub(super) fn scenario_marker_literals() -> Result<(bool, String)> {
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

pub(super) fn scenario_test_name_skips() -> Result<(bool, String)> {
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

pub(super) fn scenario_self_fingerprint() -> Result<(bool, String)> {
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
    h.mutate_full(|snapshot| {
        snapshot.state.tasks_completed_this_session += 1;
        Ok(())
    })?;
    let after = evidence::fingerprint(&h, requirement, &gates_file)?;
    check(
        before.digest == after.digest,
        "mutable harness state is excluded from fingerprints".to_owned(),
    )
}

pub(super) fn scenario_verified_reopened() -> Result<(bool, String)> {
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
    let status = h
        .snapshot_full()?
        .tasks
        .by_id("T-A")
        .map(|task| task.status);
    check(
        status == Some(crate::model::TaskStatus::Ready),
        format!("status after source change: {status:?}"),
    )
}

pub(super) fn scenario_unrelated_requirement() -> Result<(bool, String)> {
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
