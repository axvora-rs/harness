#![allow(clippy::expect_used, clippy::unwrap_used)]

//! Plugin packaging: install, status, merge and uninstall for both clients.

use axvora_harness::plugin_package::{self, Client};

fn project() -> tempfile::TempDir {
    tempfile::tempdir().expect("tempdir")
}

#[test]
fn opencode_install_status_uninstall_roundtrip() {
    let directory = project();
    let report =
        plugin_package::install(directory.path(), Client::Opencode, false).expect("install");
    assert!(report.config.exists());
    for file in &report.written {
        assert!(file.exists(), "{}", file.display());
    }
    let config: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&report.config).expect("config"))
            .expect("json");
    assert_eq!(config["mcp"]["servers"]["axvora"]["type"], "local");
    assert_eq!(
        config["mcp"]["servers"]["axvora"]["command"],
        serde_json::json!(["axvora-harness", "mcp", "serve"])
    );

    let status = plugin_package::status(directory.path(), Client::Opencode).expect("status");
    assert!(status.installed);
    assert!(status.configured);

    let uninstall =
        plugin_package::uninstall(directory.path(), Client::Opencode).expect("uninstall");
    assert!(uninstall.config_changed);
    let status = plugin_package::status(directory.path(), Client::Opencode).expect("status");
    assert!(!status.installed);
    assert!(!status.configured);
}

#[test]
fn opencode_install_preserves_unrelated_configuration() {
    let directory = project();
    std::fs::create_dir_all(directory.path().join(".opencode")).expect("dir");
    std::fs::write(
        directory.path().join(".opencode/opencode.json"),
        r#"{"theme":"axvora","plugins":["other"],"mcp":{"servers":{"github":{"type":"remote","url":"http://127.0.0.1:1/mcp"}}}}"#,
    )
    .expect("config");
    plugin_package::install(directory.path(), Client::Opencode, false).expect("install");
    let config: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(directory.path().join(".opencode/opencode.json")).expect("read"),
    )
    .expect("json");
    assert_eq!(config["theme"], "axvora");
    assert!(
        config["plugins"]
            .as_array()
            .expect("plugins")
            .iter()
            .any(|entry| entry == "other")
    );
    assert!(config["mcp"]["servers"]["github"].is_object());
}

#[test]
fn opencode_install_refuses_jsonc() {
    let directory = project();
    std::fs::write(directory.path().join("opencode.jsonc"), "{}").expect("config");
    let error = plugin_package::install(directory.path(), Client::Opencode, false)
        .expect_err("jsonc must be refused");
    assert!(error.to_string().contains("JSONC"));
}

#[test]
fn opencode_install_refuses_conflicting_mcp_without_force() {
    let directory = project();
    std::fs::create_dir_all(directory.path().join(".opencode")).expect("dir");
    std::fs::write(
        directory.path().join(".opencode/opencode.json"),
        r#"{"mcp":{"servers":{"axvora":{"type":"remote","url":"http://127.0.0.1:1/mcp"}}}}"#,
    )
    .expect("config");
    assert!(plugin_package::install(directory.path(), Client::Opencode, false).is_err());
    plugin_package::install(directory.path(), Client::Opencode, true).expect("forced install");
}

#[test]
fn shared_manifest_matches_embedded_client_views() {
    let manifest: serde_json::Value =
        serde_json::from_str(plugin_package::plugin_manifest()).expect("manifest json");
    assert_eq!(manifest["name"], "axvora");
    assert_eq!(manifest["version"], plugin_package::PLUGIN_VERSION);
    assert_eq!(
        manifest["$schema"],
        "https://agent-plugins.org/schemas/1.0.0/plugin.schema.json"
    );
    assert_eq!(manifest["mcpServers"], "./mcp.json");
    let extension = &manifest["extensions"]["org.axvora"];
    assert_eq!(extension["id"], plugin_package::PLUGIN_ID);
    assert_eq!(
        extension["clients"]["opencode"]["entry"],
        "opencode/server.ts"
    );
    assert_eq!(extension["clients"]["codex"]["hooks"], "hooks/hooks.json");

    let mcp: serde_json::Value =
        serde_json::from_str(plugin_package::mcp_manifest()).expect("mcp json");
    assert_eq!(mcp["mcpServers"]["axvora"]["command"], "axvora-harness");
    assert_eq!(
        mcp["mcpServers"]["axvora"]["args"],
        serde_json::json!(["mcp", "serve"])
    );

    let hooks: serde_json::Value =
        serde_json::from_str(plugin_package::codex_hook_manifest()).expect("hooks json");
    let commands: Vec<&str> = hooks["hooks"]
        .as_object()
        .expect("hooks")
        .values()
        .filter_map(serde_json::Value::as_array)
        .flatten()
        .filter_map(|group| group["hooks"].as_array())
        .flatten()
        .filter_map(|handler| handler["command"].as_str())
        .collect();
    assert!(!commands.is_empty());
    assert!(
        commands
            .iter()
            .all(|command| command.starts_with("axvora-harness plugin hook codex"))
    );
}

#[test]
fn codex_install_merges_hooks_and_toml_then_removes_only_ours() {
    let directory = project();
    std::fs::create_dir_all(directory.path().join(".codex")).expect("dir");
    std::fs::write(
        directory.path().join(".codex/hooks.json"),
        r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"user-hook"}]}]}}"#,
    )
    .expect("hooks");
    std::fs::write(
        directory.path().join(".codex/config.toml"),
        "# keep me\nmodel = \"gpt\"\n",
    )
    .expect("config");

    plugin_package::install(directory.path(), Client::Codex, false).expect("install");
    // Idempotent: no duplicate handlers.
    plugin_package::install(directory.path(), Client::Codex, false).expect("reinstall");

    let hooks: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(directory.path().join(".codex/hooks.json")).expect("hooks"),
    )
    .expect("json");
    let stop = hooks["hooks"]["Stop"].as_array().expect("stop");
    assert_eq!(
        stop.iter()
            .filter(|group| group["hooks"][0]["command"]
                .as_str()
                .is_some_and(|command| command.starts_with("axvora-harness")))
            .count(),
        1
    );
    assert!(
        stop.iter()
            .any(|group| group["hooks"][0]["command"] == "user-hook")
    );
    let config =
        std::fs::read_to_string(directory.path().join(".codex/config.toml")).expect("config");
    assert!(config.contains("# keep me"));
    assert!(config.contains("[mcp_servers.axvora]"));
    assert_eq!(config.matches("[mcp_servers.axvora]").count(), 1);

    let report = plugin_package::uninstall(directory.path(), Client::Codex).expect("uninstall");
    assert!(report.config_changed);
    let config =
        std::fs::read_to_string(directory.path().join(".codex/config.toml")).expect("config");
    assert!(config.contains("# keep me"));
    assert!(!config.contains("[mcp_servers.axvora]"));
    let hooks: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(directory.path().join(".codex/hooks.json")).expect("hooks"),
    )
    .expect("json");
    assert_eq!(
        hooks["hooks"]["Stop"][0]["hooks"][0]["command"],
        "user-hook"
    );
    assert!(hooks["hooks"]["SessionStart"].is_null());
}
