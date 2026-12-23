//! Regression tests for task-scoped OpenCode runtime isolation.

#![allow(clippy::expect_used)]

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::Command;

use super::{
    environment::{HostEnvironment, configure_environment},
    state::recover_stale_run_directories,
    *,
};

fn env_map(command: &Command) -> BTreeMap<String, Option<String>> {
    command
        .get_envs()
        .map(|(key, value)| {
            (
                key.to_string_lossy().into_owned(),
                value.map(|value| value.to_string_lossy().into_owned()),
            )
        })
        .collect()
}

fn external(root: &Path) -> OpenCodeConfig {
    OpenCodeConfig::default()
        .with_binary("/bin/true")
        .with_project_root(root)
        .with_model("acme/model-1")
        .with_data_policy(OpenCodeDataPolicy::ExternalAuthorized)
        .with_external_provider("acme")
}

fn scoped_scope(root: &Path) -> TaskScope {
    let skill = root.join("skills/tenancy");
    fs::create_dir_all(&skill).expect("skill directory");
    fs::write(skill.join("SKILL.md"), "# tenancy\n").expect("skill manifest");
    let instruction = root.join("MANDATORY.md");
    fs::write(&instruction, "never weaken a gate\n").expect("instruction");
    TaskScope::new()
        .with_agent("rust-reviewer")
        .with_instruction_path(&instruction)
        .with_instruction_text("mandatory-0", "preserve evidence")
        .with_skill("tenancy", &skill)
        .with_mcp_server(
            "github",
            McpServerEntry::Remote {
                url: "https://mcp.example.test/github".to_owned(),
            },
        )
        .with_mcp_server(
            "docs",
            McpServerEntry::Local {
                command: vec!["mcp-docs".to_owned(), "--stdio".to_owned()],
                cwd: None,
            },
        )
        .with_mcp_tool("github", "create_issue")
        .with_plugin("acme.plugin")
        .with_native_tools(["read".to_owned(), "shell".to_owned()])
}

#[test]
fn external_provider_keeps_credentials_but_isolates_configuration() {
    let temp = tempfile::tempdir().expect("tempdir");
    let config = external(temp.path()).with_scope(scoped_scope(temp.path()));
    let mut command = Command::new("/bin/true");
    let directory = configure_environment(&mut command, &config, &HostEnvironment::empty())
        .expect("scoped environment");
    let env = env_map(&command);

    assert_eq!(
        env.get("OPENCODE_CONFIG_DIR").and_then(Option::as_deref),
        Some(directory.to_string_lossy().as_ref())
    );
    assert!(
        env.get("OPENCODE_CONFIG_CONTENT")
            .is_some_and(Option::is_some)
    );
    assert_eq!(
        env.get("OPENCODE_CONFIG_PROJECT_DISABLE")
            .and_then(Option::as_deref),
        Some("1")
    );
    assert!(env.get("OPENCODE_TEST_HOME").is_some_and(Option::is_some));
    // Credential and home locations are inherited, never copied.
    assert!(!env.contains_key("HOME"));
    assert!(!env.contains_key("XDG_DATA_HOME"));
    assert_eq!(env.get("OPENCODE_CONFIG"), Some(&None));

    let document: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(directory.join("opencode.json")).expect("document"),
    )
    .expect("json");
    assert_eq!(document["model"], "acme/model-1");
    assert_eq!(
        document["mcp"]["servers"]
            .as_object()
            .map(serde_json::Map::len),
        Some(2)
    );
    assert!(document["mcp"]["servers"].get("docs").is_some());
    assert_eq!(document["skills"].as_array().map(Vec::len), Some(1));
    assert_eq!(document["plugins"], serde_json::json!(["acme.plugin"]));
    assert_eq!(
        document["agents"]["rust-reviewer"]["model"]["providerID"],
        "acme"
    );
    let policies = document["policies"].as_array().expect("policies");
    assert_eq!(policies[0]["action"], "provider.use");
    assert_eq!(policies[0]["effect"], "deny");
    assert_eq!(policies[1]["resource"], "acme");
    assert_eq!(policies[1]["effect"], "allow");

    let _ = fs::remove_dir_all(directory);
}

#[test]
fn local_provider_isolates_every_state_root() {
    let temp = tempfile::tempdir().expect("tempdir");
    let config = OpenCodeConfig::default()
        .with_binary("/bin/true")
        .with_project_root(temp.path())
        .with_model("ollama/qwen")
        .with_data_policy(OpenCodeDataPolicy::LocalOllama)
        .with_scope(TaskScope::new().with_skill("tenancy", temp.path().join("skills/tenancy")));
    let host = HostEnvironment::empty().with("PATH", "/usr/bin:/bin");
    let mut command = Command::new("/bin/true");
    let directory = configure_environment(&mut command, &config, &host).expect("local environment");
    let env = env_map(&command);

    let root = fs::canonicalize(temp.path()).expect("canonical root");
    let root = root.to_string_lossy();
    let home = env.get("HOME").and_then(Option::as_deref).expect("HOME");
    assert!(home.starts_with(root.as_ref()));
    for name in [
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_CACHE_HOME",
        "XDG_STATE_HOME",
    ] {
        let value = env.get(name).and_then(Option::as_deref).expect(name);
        assert!(value.starts_with(root.as_ref()), "{name}");
    }
    assert_eq!(
        env.get("PATH").and_then(Option::as_deref),
        Some("/usr/bin:/bin")
    );
    let document: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(directory.join("opencode.json")).expect("document"),
    )
    .expect("json");
    assert!(document["providers"]["ollama"].is_object());
    assert_eq!(
        document["providers"]["ollama"]["settings"]["baseURL"],
        "http://127.0.0.1:11434/v1"
    );

    let _ = fs::remove_dir_all(directory);
}

#[test]
fn unselected_mcp_servers_skills_and_plugins_are_excluded() {
    let temp = tempfile::tempdir().expect("tempdir");
    let skill = temp.path().join("skills/tenancy");
    fs::create_dir_all(&skill).expect("skill");
    let config = external(temp.path()).with_scope(
        TaskScope::new()
            .with_skill("tenancy", &skill)
            .with_mcp_server(
                "github",
                McpServerEntry::Remote {
                    url: "https://mcp.example.test/github".to_owned(),
                },
            ),
    );
    let mut command = Command::new("/bin/true");
    let directory = configure_environment(&mut command, &config, &HostEnvironment::empty())
        .expect("scoped environment");
    let document: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(directory.join("opencode.json")).expect("document"),
    )
    .expect("json");

    assert!(document["mcp"]["servers"].get("sentry").is_none());
    assert!(document["mcp"]["servers"].get("github").is_some());
    assert_eq!(document["skills"].as_array().map(Vec::len), Some(1));
    assert_eq!(document["plugins"], serde_json::json!([]));
    let policies = document["policies"].as_array().expect("policies");
    assert!(policies.iter().any(|policy| {
        policy["action"] == "mcp.use" && policy["resource"] == "*" && policy["effect"] == "deny"
    }));
    assert!(policies.iter().any(|policy| {
        policy["action"] == "mcp.use"
            && policy["resource"] == "github"
            && policy["effect"] == "allow"
    }));
    assert!(policies.iter().any(|policy| {
        policy["action"] == "skill.use" && policy["resource"] == "*" && policy["effect"] == "deny"
    }));

    let _ = fs::remove_dir_all(directory);
}

#[test]
fn mandatory_instructions_survive_as_materialized_files() {
    let temp = tempfile::tempdir().expect("tempdir");
    let config = external(temp.path()).with_scope(
        TaskScope::new()
            .with_instruction_text("mandatory-0", "never weaken a gate")
            .with_instruction_text("mandatory-1", "preserve evidence"),
    );
    let mut command = Command::new("/bin/true");
    let directory = configure_environment(&mut command, &config, &HostEnvironment::empty())
        .expect("scoped environment");
    let document: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(directory.join("opencode.json")).expect("document"),
    )
    .expect("json");
    let instructions = document["instructions"].as_array().expect("instructions");
    assert_eq!(instructions.len(), 2);
    for (index, expected) in ["never weaken a gate", "preserve evidence"]
        .iter()
        .enumerate()
    {
        let path = instructions[index].as_str().expect("path");
        assert!(path.starts_with(directory.to_string_lossy().as_ref()));
        assert_eq!(fs::read_to_string(path).expect("instruction"), *expected);
    }

    let _ = fs::remove_dir_all(directory);
}

#[test]
fn concurrent_configurations_get_distinct_directories_and_content() {
    let temp = tempfile::tempdir().expect("tempdir");
    let skill = temp.path().join("skills/tenancy");
    fs::create_dir_all(&skill).expect("skill");
    let first = external(temp.path()).with_scope(TaskScope::new().with_skill("tenancy", &skill));
    let second = external(temp.path()).with_scope(TaskScope::new());
    let mut first_command = Command::new("/bin/true");
    let mut second_command = Command::new("/bin/true");
    let first_directory =
        configure_environment(&mut first_command, &first, &HostEnvironment::empty())
            .expect("first");
    let second_directory =
        configure_environment(&mut second_command, &second, &HostEnvironment::empty())
            .expect("second");

    assert_ne!(first_directory, second_directory);
    let first_document = fs::read_to_string(first_directory.join("opencode.json")).expect("first");
    let second_document =
        fs::read_to_string(second_directory.join("opencode.json")).expect("second");
    assert_ne!(first_document, second_document);
    assert!(first_document.contains("skills/tenancy"));
    assert!(!second_document.contains("skills/tenancy"));

    let _ = fs::remove_dir_all(first_directory);
    let _ = fs::remove_dir_all(second_directory);
}

#[cfg(unix)]
#[test]
fn concurrent_processes_see_their_own_configuration_and_clean_up() {
    use std::os::unix::fs::PermissionsExt;

    let temp = tempfile::tempdir().expect("tempdir");
    let skill = temp.path().join("skills/tenancy");
    fs::create_dir_all(&skill).expect("skill");
    let project = temp.path().join("project");
    fs::create_dir(&project).expect("project");

    let prepare = |name: &str, scope: TaskScope| {
        let capture = temp.path().join(name);
        fs::create_dir(&capture).expect("capture");
        let script = temp.path().join(format!("{name}.sh"));
        fs::write(
            &script,
            format!(
                "#!/bin/sh\nprintf '%s' \"$OPENCODE_CONFIG_DIR\" > '{capture}/dir'\ncat \"$OPENCODE_CONFIG_DIR/opencode.json\" > '{capture}/config'\nprintf '%s\\n' '{{\"type\":\"text\",\"sessionID\":\"ses_{name}\",\"part\":{{\"type\":\"text\",\"text\":\"ok\"}}}}'\n",
                capture = capture.display()
            ),
        )
        .expect("script");
        let mut permissions = fs::metadata(&script).expect("metadata").permissions();
        permissions.set_mode(0o700);
        fs::set_permissions(&script, permissions).expect("executable");
        let runner = OpenCodeRunner::new(external(&project).with_binary(&script).with_scope(scope))
            .expect("runner");
        (runner, capture)
    };

    let (first_runner, first_capture) =
        prepare("first", TaskScope::new().with_skill("tenancy", &skill));
    let (second_runner, second_capture) = prepare("second", TaskScope::new());
    let mut first = first_runner.spawn("first task").expect("first spawn");
    let mut second = second_runner.spawn("second task").expect("second spawn");
    assert!(first.wait().expect("first wait").success);
    assert!(second.wait().expect("second wait").success);

    let first_dir = fs::read_to_string(first_capture.join("dir")).expect("first dir");
    let second_dir = fs::read_to_string(second_capture.join("dir")).expect("second dir");
    assert_ne!(first_dir, second_dir);
    let first_config = fs::read_to_string(first_capture.join("config")).expect("first config");
    let second_config = fs::read_to_string(second_capture.join("config")).expect("second config");
    assert!(first_config.contains("skills/tenancy"));
    assert!(!second_config.contains("skills/tenancy"));
    assert!(!Path::new(&first_dir).exists());
    assert!(!Path::new(&second_dir).exists());
}

#[test]
fn crashed_run_directories_are_reclaimed_but_live_and_fresh_ones_are_kept() {
    let temp = tempfile::tempdir().expect("tempdir");
    // A real, already-exited process gives a provably dead pid.
    let mut child = Command::new("true").spawn().expect("child");
    let dead_pid = child.id();
    child.wait().expect("wait");
    let stale = temp
        .path()
        .join(format!("run-config-{dead_pid}-{}-0", 0u128));
    let live = temp
        .path()
        .join(format!("run-config-{}-{}-0", std::process::id(), 0u128));
    let fresh = temp
        .path()
        .join(format!("run-config-{dead_pid}-{}-1", u128::MAX / 2));
    fs::create_dir(&stale).expect("stale");
    fs::create_dir(&live).expect("live");
    fs::create_dir(&fresh).expect("fresh");
    let removed = recover_stale_run_directories(temp.path(), std::time::Duration::from_secs(60));
    assert_eq!(removed, 1);
    assert!(!stale.exists());
    assert!(
        live.exists(),
        "an active run directory must never be reclaimed"
    );
    assert!(fresh.exists());
}

#[test]
fn caller_directories_are_never_mutated() {
    let temp = tempfile::tempdir().expect("tempdir");
    let caller_home = temp.path().join("caller-home");
    let caller_data = temp.path().join("caller-data");
    fs::create_dir_all(&caller_home).expect("home");
    fs::create_dir_all(&caller_data).expect("data");
    fs::write(caller_home.join("auth.json"), "sentinel").expect("sentinel");
    fs::write(caller_data.join("opencode.db"), "sentinel").expect("sentinel");
    let project = temp.path().join("project");
    fs::create_dir(&project).expect("project");

    let config = external(&project);
    let mut command = Command::new("/bin/true");
    let directory = configure_environment(&mut command, &config, &HostEnvironment::empty())
        .expect("scoped environment");

    assert_eq!(
        fs::read_to_string(caller_home.join("auth.json")).expect("auth"),
        "sentinel"
    );
    assert_eq!(
        fs::read_to_string(caller_data.join("opencode.db")).expect("db"),
        "sentinel"
    );
    assert_eq!(fs::read_dir(&caller_home).expect("home entries").count(), 1);
    assert_eq!(fs::read_dir(&caller_data).expect("data entries").count(), 1);

    let _ = fs::remove_dir_all(directory);
}

#[test]
fn exposure_distinguishes_generated_from_runtime_verified() {
    let temp = tempfile::tempdir().expect("tempdir");
    let runner = OpenCodeRunner::new(
        external(temp.path())
            .with_scope(scoped_scope(temp.path()))
            .with_endpoint("https://example.test"),
    )
    .expect("runner");
    let exposure = runner.exposure();
    assert!(!exposure.runtime_verified);
    assert_eq!(exposure.skills, vec!["tenancy".to_owned()]);
    assert_eq!(
        exposure.mcp_servers,
        vec!["docs".to_owned(), "github".to_owned()]
    );
    assert_eq!(exposure.mcp_tools, vec!["github/create_issue".to_owned()]);
    assert!(!exposure.limitations.is_empty());
}
