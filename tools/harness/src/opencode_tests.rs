use std::{
    fs, io,
    process::Command,
    thread,
    time::{Duration, Instant},
};

use super::{
    environment::{path_is_present_fail_closed, system_directory_has_configuration},
    runner::command_arguments,
    *,
};

#[test]
fn parses_known_event_fields_and_preserves_unknown_event_data() {
    let input = br#"{"type":"text","sessionID":"ses_1","part":{"type":"text","text":"ok"}}
{"type":"step_finish","sessionID":"ses_1","part":{"tokens":{"input":12,"output":3},"cost":0.25,"future":true}}"#;
    let events = parse_events(input).unwrap_or_else(|error| panic!("valid events: {error}"));
    assert_eq!(events[0].text.as_deref(), Some("ok"));
    assert_eq!(events[0].session_id.as_deref(), Some("ses_1"));
    assert_eq!(
        events[1].usage.as_ref().map(|usage| usage.input_tokens),
        Some(12)
    );
    assert_eq!(events[1].raw["part"]["future"], true);
}

#[test]
fn rejects_non_json_lines_and_non_event_values() {
    assert!(matches!(
        parse_events(b"not-json\n"),
        Err(OpenCodeError::InvalidJsonEvent)
    ));
    assert!(matches!(
        parse_events(b"[]\n"),
        Err(OpenCodeError::InvalidJsonEvent)
    ));
    assert!(matches!(
        parse_events(b"{}\n"),
        Err(OpenCodeError::InvalidJsonEvent)
    ));
}

#[test]
fn validates_conflicting_session_and_worktree_configuration() {
    let root = std::env::current_dir().unwrap_or_else(|error| panic!("cwd: {error}"));
    let config = OpenCodeConfig::default()
        .with_project_root(root)
        .with_model("ollama/qwen")
        .with_data_policy(OpenCodeDataPolicy::LocalOllama)
        .with_session(SessionAction::Resume("ses_1".to_owned()))
        .with_worktree(true);
    assert!(matches!(
        OpenCodeRunner::new(config),
        Err(OpenCodeError::InvalidConfig)
    ));
}

#[test]
fn refuses_external_models_and_requires_an_explicit_local_data_policy() {
    let root = std::env::current_dir().unwrap_or_else(|error| panic!("cwd: {error}"));
    let without_policy = OpenCodeConfig::default()
        .with_project_root(&root)
        .with_model("ollama/qwen");
    assert!(matches!(
        OpenCodeRunner::new(without_policy),
        Err(OpenCodeError::InvalidConfig)
    ));

    let external = OpenCodeConfig::default()
        .with_project_root(&root)
        .with_model("openrouter/free-model")
        .with_data_policy(OpenCodeDataPolicy::LocalOllama);
    assert!(matches!(
        OpenCodeRunner::new(external),
        Err(OpenCodeError::InvalidConfig)
    ));

    let cloud = OpenCodeConfig::default()
        .with_project_root(root)
        .with_model("ollama/gemma4:cloud")
        .with_data_policy(OpenCodeDataPolicy::LocalOllama);
    assert!(matches!(
        OpenCodeRunner::new(cloud),
        Err(OpenCodeError::CloudModelNotAllowed)
    ));
}

#[test]
fn accepts_configured_local_unsloth_provider() {
    let root = std::env::current_dir().unwrap_or_else(|error| panic!("cwd: {error}"));
    let runner = OpenCodeRunner::new(
        OpenCodeConfig::default()
            .with_project_root(root)
            .with_model("unsloth/llama-3.1-8b")
            .with_endpoint("http://127.0.0.1:30000")
            .with_data_policy(OpenCodeDataPolicy::LocalUnsloth),
    )
    .unwrap_or_else(|error| panic!("configured local Unsloth provider is valid: {error}"));

    assert_eq!(runner.metadata().model, "unsloth/llama-3.1-8b");
    let manifest = &runner.metadata().capability_manifest;
    assert!(manifest.supports(crate::contracts::Capability::SessionRecovery));
    assert!(
        manifest
            .negotiate([
                crate::contracts::Capability::Cancellation,
                crate::contracts::Capability::SessionRecovery,
            ])
            .is_ok()
    );
    assert!(
        manifest
            .negotiate([crate::contracts::Capability::Streaming])
            .is_err()
    );
}

#[test]
fn builds_explicit_model_agent_resume_and_prompt_arguments() {
    let config = OpenCodeConfig::default()
        .with_model("ollama/qwen")
        .with_data_policy(OpenCodeDataPolicy::LocalOllama)
        .with_agent("rust-reviewer")
        .with_session(SessionAction::Resume("ses_1".to_owned()));
    let args = command_arguments(&config, "--literal prompt")
        .into_iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    assert_eq!(
        args,
        [
            "run",
            "--model",
            "ollama/qwen",
            "--format",
            "json",
            "--standalone",
            "--agent",
            "rust-reviewer",
            "--session",
            "ses_1",
            "--",
            "--literal prompt",
        ]
    );
}

#[cfg(unix)]
#[test]
fn runs_json_mode_and_returns_usage_from_cli_events() {
    use std::os::unix::fs::PermissionsExt;

    let temp = tempfile::tempdir().unwrap_or_else(|error| panic!("tempdir: {error}"));
    let script = temp.path().join("opencode-probe");
    fs::write(
            &script,
            "#!/bin/sh\nprintf 'diagnostic\\n' >&2\nprintf '%s\\n' '{\"type\":\"text\",\"sessionID\":\"ses_probe\",\"part\":{\"type\":\"text\",\"text\":\"ready\"}}' '{\"type\":\"step_finish\",\"sessionID\":\"ses_probe\",\"part\":{\"tokens\":{\"input\":8,\"output\":2},\"cost\":0}}'\n",
        )
        .unwrap_or_else(|error| panic!("write probe: {error}"));
    let mut permissions = fs::metadata(&script)
        .unwrap_or_else(|error| panic!("probe metadata: {error}"))
        .permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&script, permissions)
        .unwrap_or_else(|error| panic!("make probe executable: {error}"));

    let runner = OpenCodeRunner::new(
        OpenCodeConfig::default()
            .with_binary(script)
            .with_project_root(temp.path())
            .with_model("ollama/test")
            .with_data_policy(OpenCodeDataPolicy::LocalOllama),
    )
    .unwrap_or_else(|error| panic!("valid runner: {error}"));
    let mut process = runner
        .spawn("report status")
        .unwrap_or_else(|error| panic!("probe should start: {error}"));
    let result = process
        .wait()
        .unwrap_or_else(|error| panic!("probe should complete: {error}"));
    assert!(result.success);
    assert_eq!(result.session_id.as_deref(), Some("ses_probe"));
    assert_eq!(result.text, "ready");
    assert_eq!(result.stderr, "diagnostic\n");
    let usage = result
        .usage
        .unwrap_or_else(|| panic!("usage reported by step_finish"));
    assert_eq!(usage.input_tokens, 8);
    assert_eq!(usage.output_tokens, 2);
}

#[cfg(unix)]
#[test]
fn deadline_stops_child_and_reports_process_group_cleanup_failure() {
    use std::os::unix::fs::PermissionsExt;

    let temp = tempfile::tempdir().unwrap_or_else(|error| panic!("tempdir: {error}"));
    let script = temp.path().join("opencode-sleep");
    fs::write(&script, "#!/bin/sh\nexec /bin/sleep 5\n")
        .unwrap_or_else(|error| panic!("write sleeper: {error}"));
    let mut permissions = fs::metadata(&script)
        .unwrap_or_else(|error| panic!("sleeper metadata: {error}"))
        .permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&script, permissions)
        .unwrap_or_else(|error| panic!("make sleeper executable: {error}"));
    let runner = OpenCodeRunner::new(
        OpenCodeConfig::default()
            .with_binary(script)
            .with_project_root(temp.path())
            .with_model("ollama/test")
            .with_data_policy(OpenCodeDataPolicy::LocalOllama)
            .with_timeout(Duration::from_millis(50)),
    )
    .unwrap_or_else(|error| panic!("valid runner: {error}"));
    let mut process = runner
        .spawn("wait")
        .unwrap_or_else(|error| panic!("sleeper should start: {error}"));
    assert!(matches!(
        process.wait(),
        Err(OpenCodeError::TimedOut | OpenCodeError::ProcessTreeCleanup)
    ));
    assert!(matches!(
        process.cancel(),
        Ok(()) | Err(OpenCodeError::ProcessTreeCleanup)
    ));
}

#[cfg(unix)]
#[test]
fn system_configuration_checks_distinguish_absence_and_fail_closed() {
    use std::os::unix::fs::PermissionsExt;

    let temp = tempfile::tempdir().unwrap_or_else(|error| panic!("tempdir: {error}"));
    let missing = temp.path().join("missing");
    assert!(
        !path_is_present_fail_closed(&missing)
            .unwrap_or_else(|error| panic!("missing path: {error}"))
    );

    let empty = temp.path().join("empty");
    fs::create_dir(&empty).unwrap_or_else(|error| panic!("empty directory: {error}"));
    assert!(
        !system_directory_has_configuration(&empty)
            .unwrap_or_else(|error| panic!("empty config dir: {error}"))
    );

    let config = empty.join("config.json");
    fs::write(&config, "{}").unwrap_or_else(|error| panic!("config file: {error}"));
    assert!(
        system_directory_has_configuration(&empty)
            .unwrap_or_else(|error| panic!("non-empty config dir: {error}"))
    );
    assert!(
        path_is_present_fail_closed(&config).unwrap_or_else(|error| panic!("config path: {error}"))
    );

    let dangling_link = temp.path().join("managed-config-link");
    std::os::unix::fs::symlink(temp.path().join("not-created"), &dangling_link)
        .unwrap_or_else(|error| panic!("dangling symlink: {error}"));
    assert!(
        path_is_present_fail_closed(&dangling_link)
            .unwrap_or_else(|error| panic!("symlink path: {error}"))
    );
    assert!(
        system_directory_has_configuration(&dangling_link)
            .unwrap_or_else(|error| panic!("symlink config dir: {error}"))
    );

    let inaccessible = temp.path().join("inaccessible");
    fs::create_dir(&inaccessible).unwrap_or_else(|error| panic!("inaccessible directory: {error}"));
    let mut permissions = fs::metadata(&inaccessible)
        .unwrap_or_else(|error| panic!("inaccessible metadata: {error}"))
        .permissions();
    permissions.set_mode(0o000);
    fs::set_permissions(&inaccessible, permissions)
        .unwrap_or_else(|error| panic!("restrict directory permissions: {error}"));
    let hidden_path = inaccessible.join("managed.plist");
    let path_result = path_is_present_fail_closed(&hidden_path);
    let directory_result = system_directory_has_configuration(&inaccessible);
    let mut permissions = fs::metadata(&inaccessible)
        .unwrap_or_else(|error| panic!("restricted directory metadata: {error}"))
        .permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&inaccessible, permissions)
        .unwrap_or_else(|error| panic!("restore directory permissions: {error}"));

    let is_root = Command::new("id")
        .arg("-u")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .is_some_and(|uid| uid.trim() == "0");
    if !is_root {
        assert!(matches!(
            path_result,
            Err(OpenCodeError::StateDirectory(error))
                if error.kind() == io::ErrorKind::PermissionDenied
        ));
        assert!(matches!(
            directory_result,
            Err(OpenCodeError::StateDirectory(error))
                if error.kind() == io::ErrorKind::PermissionDenied
        ));
    }
}

#[cfg(unix)]
#[test]
fn deadline_cleans_descendant_that_ignores_termination() {
    use std::os::unix::fs::PermissionsExt;

    let temp = tempfile::tempdir().unwrap_or_else(|error| panic!("tempdir: {error}"));
    let script = temp.path().join("opencode-with-child");
    fs::write(
            &script,
            "#!/bin/sh\n/bin/sh -c 'trap \"\" TERM; exec /bin/sleep 30' &\nprintf '%s' \"$!\" > child.pid\nwait\n",
        )
        .unwrap_or_else(|error| panic!("write process tree script: {error}"));
    let mut permissions = fs::metadata(&script)
        .unwrap_or_else(|error| panic!("script metadata: {error}"))
        .permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&script, permissions)
        .unwrap_or_else(|error| panic!("make script executable: {error}"));

    let runner = OpenCodeRunner::new(
        OpenCodeConfig::default()
            .with_binary(&script)
            .with_project_root(temp.path())
            .with_model("ollama/test")
            .with_data_policy(OpenCodeDataPolicy::LocalOllama)
            .with_timeout(Duration::from_secs(2)),
    )
    .unwrap_or_else(|error| panic!("valid runner: {error}"));
    let mut process = runner
        .spawn("wait for child")
        .unwrap_or_else(|error| panic!("process tree should start: {error}"));
    let group_id = process.child.id();
    let child_pid_path = temp.path().join("child.pid");
    let child_pid = loop {
        if let Ok(pid) = fs::read_to_string(&child_pid_path)
            && let Ok(pid) = pid.parse::<u32>()
        {
            break pid;
        }
        assert!(
            Instant::now() < process.deadline,
            "descendant did not start before deadline"
        );
        thread::sleep(Duration::from_millis(5));
    };

    let outcome = process.wait();
    match outcome {
        Err(OpenCodeError::TimedOut) => {
            assert_eq!(unix_process_group_empty(group_id), Some(true))
        }
        Err(OpenCodeError::ProcessTreeCleanup) => {
            // Some restricted test hosts deny signaling a process group. The adapter
            // must report that uncertainty; clean up this test-owned descendant.
            let _ = Command::new("/bin/kill")
                .arg("-KILL")
                .arg("--")
                .arg(child_pid.to_string())
                .status();
        }
        other => panic!("expected a timed-out tree cleanup result, got {other:?}"),
    }
}
