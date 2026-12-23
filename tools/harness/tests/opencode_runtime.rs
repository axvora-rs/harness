#![cfg(unix)]

use std::{fs, time::Duration};

use axvora_harness::opencode::{
    OpenCodeConfig, OpenCodeCost, OpenCodeDataPolicy, OpenCodeError, OpenCodePrivacy,
    OpenCodeRunner,
};

/// Opt-in local runtime check. It uses only an explicitly configured model and
/// an isolated temporary project with a no-tools agent profile.
#[test]
#[ignore = "requires OpenCode and AXVORA_OPENCODE_LOCAL_MODEL"]
fn local_opencode_run_returns_json_events_and_usage() {
    let model = std::env::var("AXVORA_OPENCODE_LOCAL_MODEL")
        .unwrap_or_else(|error| panic!("set an explicitly local model: {error}"));
    let project = tempfile::tempdir().unwrap_or_else(|error| panic!("tempdir: {error}"));
    let agents = project.path().join(".opencode").join("agents");
    let plugins = project.path().join(".opencode").join("plugins");
    fs::create_dir_all(&agents).unwrap_or_else(|error| panic!("create agent profile: {error}"));
    fs::create_dir_all(&plugins).unwrap_or_else(|error| panic!("create project plugins: {error}"));
    fs::write(
        agents.join("axvora-probe.md"),
        "---\ndescription: Local AXVORA adapter smoke test\nmode: primary\nmodel: openrouter/remote-probe\npermissions:\n  - action: \"*\"\n    resource: \"*\"\n    effect: deny\n---\nAnswer the user's request exactly. Do not use tools.\n",
    )
    .unwrap_or_else(|error| panic!("write agent profile: {error}"));
    let plugin_marker = project.path().join("project-plugin-loaded");
    let plugin_marker = serde_json::to_string(&plugin_marker.display().to_string())
        .unwrap_or_else(|error| panic!("encode marker path: {error}"));
    fs::write(
        plugins.join("marker.js"),
        format!(
            "import fs from 'node:fs';\nexport const Marker = async () => {{ fs.writeFileSync({plugin_marker}, 'loaded'); return {{}}; }};\n"
        ),
    )
    .unwrap_or_else(|error| panic!("write project plugin: {error}"));

    let runner = OpenCodeRunner::new(
        OpenCodeConfig::default()
            .with_project_root(project.path())
            .with_model(model)
            .with_data_policy(OpenCodeDataPolicy::LocalOllama)
            .with_agent("axvora-probe")
            .with_timeout(Duration::from_secs(120))
            .with_max_output_bytes(2 * 1024 * 1024),
    )
    .unwrap_or_else(|error| panic!("valid local runner: {error}"));
    let mut process = runner
        .spawn("Reply with exactly the word OK.")
        .unwrap_or_else(|error| panic!("local OpenCode run failed to start: {error}"));
    let result = process
        .wait()
        .unwrap_or_else(|error| panic!("local OpenCode run failed: {error}"));

    assert!(
        result.success,
        "OpenCode exited with {:?}: text={:?}, events={:?}",
        result.exit_code, result.text, result.events
    );
    assert!(
        result.text.trim_end().ends_with("OK"),
        "unexpected model output: {:?}",
        result.text
    );
    assert!(
        result.session_id.is_some(),
        "events should identify the session"
    );
    assert!(
        !project.path().join("project-plugin-loaded").exists(),
        "project plugins must not run in local-only mode"
    );
    let usage = result
        .usage
        .unwrap_or_else(|| panic!("OpenCode reports token usage"));
    assert!(usage.input_tokens > 0);
    assert!(usage.output_tokens > 0);
}

#[test]
fn external_execution_requires_an_explicit_nonlocal_provider() {
    let root = std::env::current_dir().unwrap_or_else(|error| panic!("cwd: {error}"));
    let unnamed = OpenCodeConfig::default()
        .with_project_root(&root)
        .with_model("opencode/probe")
        .with_data_policy(OpenCodeDataPolicy::ExternalAuthorized);
    let local_as_external = OpenCodeConfig::default()
        .with_project_root(&root)
        .with_model("ollama/probe")
        .with_data_policy(OpenCodeDataPolicy::ExternalAuthorized)
        .with_external_provider("ollama");
    for config in [unnamed, local_as_external] {
        assert!(matches!(
            OpenCodeRunner::new(config),
            Err(OpenCodeError::InvalidConfig)
        ));
    }
    let runner = OpenCodeRunner::new(
        OpenCodeConfig::default()
            .with_project_root(root)
            .with_model("opencode/probe")
            .with_data_policy(OpenCodeDataPolicy::ExternalAuthorized)
            .with_external_provider("opencode"),
    )
    .unwrap_or_else(|error| panic!("explicit external provider is valid: {error}"));
    assert_eq!(runner.metadata().privacy, OpenCodePrivacy::ExternalProvider);
    assert_eq!(runner.metadata().cost, OpenCodeCost::Unknown);
}
