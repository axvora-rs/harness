use super::*;

pub(super) fn scenario_dependency_selection() -> Result<(bool, String)> {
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

pub(super) fn scenario_cycle_rejected() -> Result<(bool, String)> {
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

pub(super) fn scenario_failed_gate() -> Result<(bool, String)> {
    let fixture = Fixture::new("failed-gate")?;
    fixture.gate(
        "[[gates]]\nid = \"fail\"\ntier = \"fast\"\ncommand = [\"sh\", \"-c\", \"exit 1\"]\nlevel = \"unit\"\n",
    )?;
    fixture.requirement(&simple_requirement("A", "fail"))?;
    let h = fixture.h()?;
    tasks::sync(&h)?;
    let status = drive_to_verified(&h, "T-A")?;
    let snapshot = h.snapshot_full()?;
    let verified = snapshot
        .tasks
        .by_id("T-A")
        .is_some_and(|task| task.status == crate::model::TaskStatus::Verified);
    check(
        status == crate::model::TaskStatus::Failed && !verified,
        format!("status after failed gate: {}", status.as_str()),
    )
}

pub(super) fn scenario_skipped_tests() -> Result<(bool, String)> {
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

pub(super) fn scenario_placeholder() -> Result<(bool, String)> {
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

pub(super) fn scenario_interrupted() -> Result<(bool, String)> {
    let fixture = Fixture::new("interrupted")?;
    fixture.gate(&ok_gate("ok"))?;
    fixture.requirement(&simple_requirement("A", "ok"))?;
    let h = fixture.h()?;
    tasks::sync(&h)?;
    tasks::start(&h, Some("T-A"))?;
    h.mutate_full(|snapshot| {
        if let Some(task) = snapshot.tasks.by_id_mut("T-A")
            && let Some(lease) = &mut task.lease
        {
            lease.expires_at = "2000-01-01T00:00:00Z".to_owned();
        }
        Ok(())
    })?;
    let recovered = h.recover_expired_lease()?;
    let task = h.snapshot_full()?.tasks.by_id("T-A").cloned();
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

pub(super) fn scenario_corrupted_state() -> Result<(bool, String)> {
    let fixture = Fixture::new("corrupt")?;
    let h = fixture.h()?;
    h.ensure_session(None)?;
    let state_path = h.harness_dir().join("state.json");
    fs::write(&state_path, "{ this is not json")?;
    let snapshot = h.snapshot_full()?;
    let recovered = h
        .take_warnings()
        .iter()
        .any(|warning| warning.contains("restored"));
    check(
        recovered && !snapshot.state.updated_at.is_empty(),
        "state recovered from backup with a warning".to_owned(),
    )
}

pub(super) fn scenario_stale_evidence() -> Result<(bool, String)> {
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

pub(super) fn scenario_blocked_independent() -> Result<(bool, String)> {
    let fixture = Fixture::new("blocked")?;
    fixture.gate(&ok_gate("ok"))?;
    fixture.requirement(&simple_requirement("A", "ok"))?;
    fixture.requirement(&simple_requirement("B", "ok"))?;
    let h = fixture.h()?;
    tasks::sync(&h)?;
    tasks::block(&h, Some("T-A"), BlockerKind::External, "scenario blocker")?;
    let snapshot = h.snapshot_full()?;
    let requirements = h.requirements()?;
    let next = graph::next_ready(&snapshot.tasks, &requirements).map(|task| task.id.clone());
    check(
        next.as_deref() == Some("T-B"),
        format!("next ready after blocking A: {next:?}"),
    )
}

pub(super) fn scenario_architecture_gate() -> Result<(bool, String)> {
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
