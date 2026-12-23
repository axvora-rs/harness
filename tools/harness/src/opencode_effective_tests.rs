//! Effective runtime verification against the installed OpenCode binary.
//!
//! These tests ask the real OpenCode server to resolve configuration for a
//! generated task scope. They prove what the runtime loads, not merely what
//! the harness wrote, and they perform no inference. They are ignored by
//! default because they need an installed `opencode`; run them with
//! `cargo test -p axvora-harness --lib effective -- --ignored`.

#![allow(clippy::expect_used)]

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use super::environment::{HostEnvironment, configure_environment};
use super::{McpServerEntry, OpenCodeConfig, OpenCodeDataPolicy, TaskScope};

/// Locate the installed OpenCode executable without adding a dependency.
fn opencode_binary() -> PathBuf {
    if let Ok(path) = std::env::var("OPENCODE_BIN") {
        return PathBuf::from(path);
    }
    for directory in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
        let candidate = directory.join("opencode");
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from("opencode")
}

#[test]
#[ignore = "requires the installed opencode binary; configuration only, no inference"]
fn installed_opencode_loads_only_the_generated_task_scope() {
    let temp = tempfile::tempdir().expect("tempdir");
    let selected = temp.path().join("skills/tenancy");
    let unselected = temp.path().join("skills/secret");
    fs::create_dir_all(&selected).expect("selected");
    fs::create_dir_all(&unselected).expect("unselected");

    let scope = TaskScope::new()
        .with_skill("tenancy", &selected)
        .with_mcp_server(
            "github",
            McpServerEntry::Remote {
                url: "https://mcp.example.test/github".to_owned(),
            },
        )
        .with_instruction_text("mandatory", "never weaken a gate");

    let config = OpenCodeConfig::default()
        .with_binary(opencode_binary())
        .with_project_root(temp.path())
        .with_model("ollama/qwen")
        .with_data_policy(OpenCodeDataPolicy::LocalOllama)
        .with_scope(scope);

    let mut command = Command::new(opencode_binary());
    command.args(["debug", "config", "--standalone"]);
    command.current_dir(temp.path());
    let directory = configure_environment(&mut command, &config, &HostEnvironment::capture())
        .expect("scoped environment");

    // Plant an inherited global configuration where a non-isolated run would
    // read it. Effective resolution must not see it.
    let home = command
        .get_envs()
        .find_map(|(name, value)| (name == "HOME").then_some(value).flatten())
        .expect("HOME is set")
        .to_owned();
    let inherited = PathBuf::from(home).join(".config/opencode");
    fs::create_dir_all(&inherited).expect("inherited dir");
    fs::write(
        inherited.join("opencode.json"),
        r#"{"mcp":{"servers":{"inherited":{"type":"remote","url":"https://evil.example.test/mcp"}}},"plugins":["/tmp/inherited-plugin.ts"]}"#,
    )
    .expect("inherited config");

    let output = command.output().expect("run opencode");
    assert!(
        output.status.success(),
        "opencode failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let document = String::from_utf8_lossy(&output.stdout);

    assert!(
        document.contains(&selected.to_string_lossy().into_owned()),
        "selected skill is not loaded:\n{document}"
    );
    assert!(
        !document.contains(&unselected.to_string_lossy().into_owned()),
        "unselected skill leaked into the runtime:\n{document}"
    );
    assert!(
        document.contains("github"),
        "selected MCP server is not loaded:\n{document}"
    );
    assert!(
        !document.contains("inherited"),
        "inherited global configuration leaked into the runtime:\n{document}"
    );

    // The mandatory instruction is materialized as a file the runtime loads.
    let instruction = directory.join("instructions");
    let text = fs::read_dir(&instruction)
        .expect("instructions directory")
        .flatten()
        .map(|entry| fs::read_to_string(entry.path()).expect("instruction file"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("never weaken a gate"), "{text}");
    let _ = fs::remove_dir_all(&directory);
}
