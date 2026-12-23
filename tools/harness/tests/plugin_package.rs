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
    assert!(
        !directory
            .path()
            .join(".opencode/plugins/axvora/server.ts")
            .exists(),
        "a refused install must not leave plugin files"
    );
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
    assert_eq!(
        manifest["extensions"]["com.openai"]["hooks"],
        "./hooks/hooks.json"
    );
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
fn install_refuses_symlinked_state_directory() {
    use std::os::unix::fs::symlink;

    let directory = project();
    let outside = project();
    std::fs::create_dir_all(directory.path().join(".opencode")).expect("dir");
    symlink(outside.path(), directory.path().join(".opencode/plugins")).expect("symlink");
    let error = plugin_package::install(directory.path(), Client::Opencode, false)
        .expect_err("symlink must be refused");
    assert!(error.to_string().contains("symlink"), "{error}");
    assert!(!outside.path().join("axvora").exists());
}

#[test]
fn install_writes_only_inside_the_project() {
    let directory = project();
    for client in [Client::Opencode, Client::Codex] {
        let report = plugin_package::install(directory.path(), client, false).expect("install");
        assert!(
            report.config.starts_with(directory.path()),
            "{}",
            report.config.display()
        );
        assert!(
            report
                .written
                .iter()
                .all(|path| path.starts_with(directory.path())),
            "{:?}",
            report.written
        );
    }
}

#[test]
fn rollback_rejects_modified_metadata_and_backups() {
    let directory = project();
    let outside = project();
    let victim = outside.path().join("user-file");
    std::fs::write(&victim, "keep").expect("victim");
    std::fs::create_dir_all(directory.path().join(".codex")).expect("codex");
    std::fs::write(
        directory.path().join(".codex/config.toml"),
        "# user config\n",
    )
    .expect("config");
    plugin_package::install(directory.path(), Client::Codex, false).expect("install");
    let snapshot = directory.path().join(".axvora/plugin-rollback/codex");
    let meta_path = snapshot.join("meta.json");
    let original = std::fs::read_to_string(&meta_path).expect("metadata");
    let mut meta: serde_json::Value = serde_json::from_str(&original).expect("json");
    meta["files"][0]["path"] = serde_json::json!(victim);
    std::fs::write(&meta_path, meta.to_string()).expect("modified metadata");
    assert!(plugin_package::rollback(directory.path(), Client::Codex).is_err());
    assert_eq!(std::fs::read_to_string(&victim).expect("victim"), "keep");
    std::fs::write(&meta_path, original).expect("restore metadata");
    std::fs::write(snapshot.join("before/config"), "corrupt").expect("corrupt backup");
    assert!(plugin_package::rollback(directory.path(), Client::Codex).is_err());
}

#[cfg(unix)]
#[test]
fn install_refuses_symlinked_asset_and_backup() {
    use std::os::unix::fs::symlink;

    let directory = project();
    let outside = project();
    let victim = outside.path().join("user-file");
    std::fs::write(&victim, "keep").expect("victim");
    let assets = directory.path().join(".opencode/plugins/axvora");
    std::fs::create_dir_all(&assets).expect("assets");
    symlink(&victim, assets.join("server.ts")).expect("asset symlink");
    assert!(plugin_package::install(directory.path(), Client::Opencode, true).is_err());
    assert_eq!(std::fs::read_to_string(&victim).expect("victim"), "keep");
    std::fs::remove_file(assets.join("server.ts")).expect("remove symlink");
    std::fs::write(directory.path().join("opencode.json"), "{}").expect("config");
    symlink(&victim, directory.path().join("opencode.json.bak")).expect("backup symlink");
    assert!(plugin_package::install(directory.path(), Client::Opencode, true).is_err());
    assert_eq!(std::fs::read_to_string(&victim).expect("victim"), "keep");
}

#[test]
fn uninstall_preserves_modified_assets_and_configuration() {
    let directory = project();
    let report =
        plugin_package::install(directory.path(), Client::Opencode, false).expect("install");
    let asset = directory.path().join(".opencode/plugins/axvora/server.ts");
    std::fs::write(&asset, "user changes").expect("modify asset");
    let config = std::fs::read_to_string(&report.config).expect("config");
    assert!(plugin_package::uninstall(directory.path(), Client::Opencode).is_err());
    assert_eq!(
        std::fs::read_to_string(asset).expect("asset"),
        "user changes"
    );
    assert_eq!(
        std::fs::read_to_string(report.config).expect("config"),
        config
    );
}

#[test]
fn codex_preserves_foreign_handlers_and_server_settings() {
    let directory = project();
    let codex = directory.path().join(".codex");
    std::fs::create_dir_all(&codex).expect("codex");
    let config = codex.join("config.toml");
    std::fs::write(&config, "[mcp_servers.axvora]\ncommand = 'other'\n").expect("config");
    assert!(plugin_package::install(directory.path(), Client::Codex, false).is_err());
    plugin_package::install(directory.path(), Client::Codex, true).expect("force");
    let hooks = codex.join("hooks.json");
    let mut document: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&hooks).expect("hooks")).expect("json");
    document["hooks"]["SessionStart"][0]["hooks"]
        .as_array_mut()
        .expect("handlers")
        .push(serde_json::json!({"command":"other"}));
    std::fs::write(&hooks, document.to_string()).expect("hooks");
    std::fs::write(&config, "[mcp_servers.axvora]\ncommand = 'other'\n").expect("config");
    plugin_package::uninstall(directory.path(), Client::Codex).expect("uninstall");
    let remaining: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(hooks).expect("hooks")).expect("json");
    assert_eq!(
        remaining["hooks"]["SessionStart"][0]["hooks"][0]["command"],
        "other"
    );
    assert!(
        std::fs::read_to_string(config)
            .expect("config")
            .contains("other")
    );
}

#[test]
fn rollback_restores_previous_configuration_and_files() {
    let directory = project();
    std::fs::create_dir_all(directory.path().join(".opencode")).expect("dir");
    std::fs::write(
        directory.path().join(".opencode/opencode.json"),
        r#"{"theme":"keep-me"}"#,
    )
    .expect("config");
    plugin_package::install(directory.path(), Client::Opencode, false).expect("install");
    let installed: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(directory.path().join(".opencode/opencode.json")).expect("read"),
    )
    .expect("json");
    assert!(installed["plugins"].is_array());

    let report = plugin_package::rollback(directory.path(), Client::Opencode).expect("rollback");
    assert_eq!(report.client, Client::Opencode);
    let restored: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(directory.path().join(".opencode/opencode.json")).expect("read"),
    )
    .expect("json");
    assert_eq!(restored, serde_json::json!({ "theme": "keep-me" }));
    assert!(
        !directory
            .path()
            .join(".opencode/plugins/axvora/server.ts")
            .exists()
    );
    // The snapshot is consumed: rollback cannot be replayed.
    assert!(plugin_package::rollback(directory.path(), Client::Opencode).is_err());
}

#[test]
fn concurrent_installs_are_serialized_and_idempotent() {
    let directory = project();
    let root = directory.path().to_path_buf();
    let first = std::thread::spawn({
        let root = root.clone();
        move || plugin_package::install(&root, Client::Opencode, false)
    });
    let second =
        std::thread::spawn(move || plugin_package::install(&root, Client::Opencode, false));
    first.join().expect("thread").expect("first install");
    second.join().expect("thread").expect("second install");
    let config: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(directory.path().join(".opencode/opencode.json")).expect("read"),
    )
    .expect("json");
    let plugins = config["plugins"].as_array().expect("plugins");
    assert_eq!(
        plugins
            .iter()
            .filter(|entry| entry
                .as_str()
                .is_some_and(|value| value.ends_with("/plugins/axvora")))
            .count(),
        1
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
        "# keep me\nmodel = \"gpt\"   # inline\n[other]\nx = [1,2,3] # array comment\n",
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
    assert!(config.contains("model = \"gpt\"   # inline"));
    assert!(config.contains("x = [1,2,3] # array comment"));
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
