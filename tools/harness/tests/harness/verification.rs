use super::*;

#[test]
fn evidence_fingerprint_tracks_only_resolved_local_dependencies()
-> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"a\", \"b\", \"unrelated\"]\nresolver = \"2\"\n",
    )?;
    for (name, dependencies) in [
        ("a", "[dependencies]\nb = { path = \"../b\" }\n"),
        ("b", ""),
        ("unrelated", ""),
    ] {
        std::fs::create_dir_all(root.join(name).join("src"))?;
        std::fs::write(
            root.join(name).join("Cargo.toml"),
            format!(
                "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n{dependencies}"
            ),
        )?;
        std::fs::write(
            root.join(name).join("src/lib.rs"),
            "pub fn value() -> u8 { 1 }\n",
        )?;
    }
    let lock = std::process::Command::new("cargo")
        .args(["generate-lockfile", "--offline"])
        .current_dir(root)
        .output()?;
    assert!(
        lock.status.success(),
        "{}",
        String::from_utf8_lossy(&lock.stderr)
    );
    store::init(root)?;
    std::fs::write(
        root.join(".harness/requirements.toml"),
        "[[requirements]]\nid = \"A\"\ntitle = \"A\"\nimplementation = [\"a/src\"]\ngates = [\"fmt\"]\n",
    )?;
    let harness = store::Harness::open(root)?;
    let requirement = harness.requirements()?.requirements.remove(0);
    let gates = harness.gates()?;
    let baseline = axvora_harness::evidence::fingerprint(&harness, &requirement, &gates)?;

    std::fs::write(root.join("b/src/lib.rs"), "pub fn value() -> u8 { 2 }\n")?;
    let dependency_changed = axvora_harness::evidence::fingerprint(&harness, &requirement, &gates)?;
    assert_ne!(
        baseline.digest,
        dependency_changed.digest,
        "baseline inputs: {:?}; changed inputs: {:?}",
        baseline.files.keys().collect::<Vec<_>>(),
        dependency_changed.files.keys().collect::<Vec<_>>()
    );

    std::fs::write(
        root.join("unrelated/src/lib.rs"),
        "pub fn value() -> u8 { 3 }\n",
    )?;
    let unrelated_changed = axvora_harness::evidence::fingerprint(&harness, &requirement, &gates)?;
    assert_eq!(dependency_changed.digest, unrelated_changed.digest);
    Ok(())
}

#[test]
fn workspace_gate_failure_preserves_component_verification()
-> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let harness = prepare_verification_fixture(
        temp.path(),
        "schema = 1\n[[gates]]\nid = \"component\"\nscope = \"component\"\ncommand = [\"sh\", \"-c\", \"exit 0\"]\nlevel = \"unit\"\n[[gates]]\nid = \"workspace\"\nscope = \"workspace\"\ncommand = [\"sh\", \"-c\", \"exit 1\"]\nlevel = \"unit\"\n",
    )?;
    axvora_harness::tasks::sync(&harness)?;
    axvora_harness::tasks::start(&harness, Some("T-A"))?;
    axvora_harness::tasks::complete(&harness, Some("T-A"))?;
    axvora_harness::tasks::review_outcome(&harness, Some("T-A"), true, "test", &[])?;
    let report = axvora_harness::tasks::verify(&harness, Some("T-A"), &[], false)?;
    assert_eq!(
        report.verification_status,
        axvora_harness::model::VerificationStatus::ComponentVerified
    );
    let task = axvora_harness::tasks::show(&harness, "T-A")?;
    assert_eq!(task.status, TaskStatus::Failed);
    assert_eq!(task.verification_status, report.verification_status);
    Ok(())
}

#[test]
fn missing_integration_gate_is_reported_as_integration_blocked()
-> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let harness = prepare_verification_fixture(
        temp.path(),
        "schema = 1\n[[gates]]\nid = \"component\"\nscope = \"component\"\ncommand = [\"sh\", \"-c\", \"exit 0\"]\nlevel = \"unit\"\n[[gates]]\nid = \"workspace\"\nscope = \"integration\"\ncommand = [\"axvora-missing-gate-command\"]\nlevel = \"unit\"\n",
    )?;
    axvora_harness::tasks::sync(&harness)?;
    axvora_harness::tasks::start(&harness, Some("T-A"))?;
    axvora_harness::tasks::complete(&harness, Some("T-A"))?;
    axvora_harness::tasks::review_outcome(&harness, Some("T-A"), true, "test", &[])?;
    let report = axvora_harness::tasks::verify(&harness, Some("T-A"), &[], false)?;
    assert_eq!(
        report.verification_status,
        axvora_harness::model::VerificationStatus::IntegrationBlocked
    );
    Ok(())
}

#[test]
fn completed_task_can_be_reviewed_by_a_new_session_without_an_active_lease()
-> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let harness = prepare_verification_fixture(
        temp.path(),
        "schema = 1\n[[gates]]\nid = \"component\"\nscope = \"component\"\ncommand = [\"sh\", \"-c\", \"exit 0\"]\nlevel = \"unit\"\n[[gates]]\nid = \"workspace\"\nscope = \"workspace\"\ncommand = [\"sh\", \"-c\", \"exit 0\"]\nlevel = \"unit\"\n",
    )?;
    axvora_harness::tasks::sync(&harness)?;
    axvora_harness::tasks::start(&harness, Some("T-A"))?;
    axvora_harness::tasks::complete(&harness, Some("T-A"))?;

    harness.ensure_session(Some("independent-reviewer"))?;
    axvora_harness::tasks::review_outcome(&harness, Some("T-A"), true, "independent", &[])?;
    assert_eq!(
        axvora_harness::tasks::show(&harness, "T-A")?.status,
        TaskStatus::Verifying
    );
    Ok(())
}

#[test]
fn agents_receive_distinct_sessions_and_cannot_take_each_others_task()
-> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    store::init(temp.path())?;
    std::fs::write(
        temp.path().join(".harness/requirements.toml"),
        "[[requirements]]\nid = \"A\"\ntitle = \"A\"\nimplementation = [\"src.rs\"]\n\n[[requirements]]\nid = \"B\"\ntitle = \"B\"\nimplementation = [\"src.rs\"]\n",
    )?;
    let first = store::Harness::open(temp.path())?;
    let second = store::Harness::open(temp.path())?;
    axvora_harness::tasks::sync(&first)?;
    let first_session = first.ensure_session(Some("agent-a"))?;
    let second_session = second.ensure_session(Some("agent-b"))?;
    assert_ne!(first_session, second_session);

    axvora_harness::tasks::start(&first, Some("T-A"))?;
    axvora_harness::tasks::start(&second, Some("T-B"))?;
    assert!(axvora_harness::tasks::complete(&second, Some("T-A")).is_err());
    assert_eq!(axvora_harness::tasks::complete(&first, None)?, "T-A");
    assert_eq!(axvora_harness::tasks::complete(&second, None)?, "T-B");
    let snapshot = first.snapshot()?;
    assert_eq!(snapshot.state.active_tasks.len(), 0);
    Ok(())
}

#[test]
fn completing_one_task_preserves_another_active_task_in_the_same_session()
-> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    store::init(temp.path())?;
    std::fs::write(
        temp.path().join(".harness/requirements.toml"),
        "[[requirements]]\nid = \"A\"\ntitle = \"A\"\nimplementation = [\"src.rs\"]\ngates = [\"component\", \"workspace\"]\nrequired_level = \"unit\"\n\n[[requirements]]\nid = \"B\"\ntitle = \"B\"\nimplementation = [\"src.rs\"]\n",
    )?;
    std::fs::write(
        temp.path().join(".harness/quality-gates.toml"),
        "[[gates]]\nid = \"component\"\nscope = \"component\"\ncommand = [\"sh\", \"-c\", \"exit 0\"]\nlevel = \"unit\"\n\n[[gates]]\nid = \"workspace\"\nscope = \"workspace\"\ncommand = [\"sh\", \"-c\", \"exit 0\"]\nlevel = \"unit\"\n",
    )?;
    std::fs::write(temp.path().join("src.rs"), "pub fn value() -> u8 { 1 }\n")?;

    let harness = store::Harness::open(temp.path())?;
    tasks::sync(&harness)?;
    let session = harness.ensure_session(None)?;
    tasks::start(&harness, Some("T-A"))?;
    tasks::start(&harness, Some("T-B"))?;
    assert_eq!(
        harness
            .snapshot()?
            .state
            .active_tasks
            .get(&session)
            .map(String::as_str),
        Some("T-B")
    );

    tasks::complete(&harness, Some("T-A"))?;
    tasks::review_outcome(&harness, Some("T-A"), true, "test", &[])?;
    let report = tasks::verify(&harness, Some("T-A"), &[], false)?;
    assert_eq!(report.status, TaskStatus::Verified);
    assert_eq!(
        harness
            .snapshot()?
            .state
            .active_tasks
            .get(&session)
            .map(String::as_str),
        Some("T-B")
    );
    assert_eq!(tasks::complete(&harness, None)?, "T-B");
    Ok(())
}
