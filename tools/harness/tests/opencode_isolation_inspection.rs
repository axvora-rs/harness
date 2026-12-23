//! Read-only inspection of the installed OpenCode CLI's effective configuration.
//!
//! These checks need the real CLI and are ignored by default. They never run a
//! model: `debug config`, `debug paths`, and `debug agents` only report what the
//! process would load. The background service is avoided with `--standalone`.

#![cfg(unix)]
#![allow(clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Fixture {
    _directory: tempfile::TempDir,
    root: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let directory = tempfile::tempdir().expect("temp dir");
        let root = directory.path().to_path_buf();
        for path in [
            root.join("home/.config/opencode"),
            root.join("home/.local/share"),
            root.join("run"),
            root.join("iso-home"),
            root.join("iso-cache"),
            root.join("iso-state"),
            root.join("project"),
        ] {
            fs::create_dir_all(path).expect("fixture directory");
        }
        fs::write(
            root.join("home/.config/opencode/opencode.json"),
            r#"{"agents":{"global-sentinel":{"description":"sentinel"}}}"#,
        )
        .expect("global config");
        Self {
            _directory: directory,
            root,
        }
    }

    fn command(&self) -> Command {
        let mut command = Command::new("opencode");
        command
            .current_dir(self.root.join("project"))
            .env("HOME", self.root.join("home"))
            .env("XDG_CONFIG_HOME", self.root.join("home/.config"))
            .env("XDG_DATA_HOME", self.root.join("home/.local/share"))
            .env("XDG_CACHE_HOME", self.root.join("iso-cache"))
            .env("XDG_STATE_HOME", self.root.join("iso-state"))
            .env_remove("OPENCODE_CONFIG")
            .env_remove("OPENCODE_CONFIG_CONTENT")
            .env_remove("OPENCODE_CONFIG_DIR")
            .env_remove("OPENCODE_CONFIG_PROJECT_DISABLE")
            .env_remove("OPENCODE_TEST_HOME");
        command
    }

    fn isolated(&self) -> Command {
        let mut command = self.command();
        command
            .env("OPENCODE_TEST_HOME", self.root.join("iso-home"))
            .env("OPENCODE_CONFIG_DIR", self.root.join("run"))
            .env(
                "OPENCODE_CONFIG_CONTENT",
                r#"{"agents":{"task-agent":{"description":"task"}}}"#,
            )
            .env("OPENCODE_CONFIG_PROJECT_DISABLE", "1")
            .env("OPENCODE_DISABLE_CLAUDE_CODE", "1")
            .env("OPENCODE_DISABLE_CLAUDE_CODE_SKILLS", "1");
        command
    }

    fn output(command: &mut Command, args: &[&str]) -> Output {
        let output = command
            .args(args)
            .output()
            .unwrap_or_else(|error| panic!("run opencode: {error}"));
        assert!(
            output.status.success(),
            "opencode {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output
    }

    fn text(&self, command: &mut Command, args: &[&str]) -> String {
        String::from_utf8_lossy(&Self::output(command, args).stdout).into_owned()
    }
}

fn assert_paths(text: &str, root: &Path) {
    let expected = [
        ("home", root.join("iso-home")),
        ("data", root.join("home/.local/share/opencode")),
        ("config", root.join("run")),
        ("cache", root.join("iso-cache/opencode")),
        ("state", root.join("iso-state/opencode")),
    ];
    for (name, path) in expected {
        let line = text
            .lines()
            .find(|line| line.trim_start().starts_with(name))
            .unwrap_or_else(|| panic!("missing {name} in:\n{text}"));
        assert!(
            line.contains(path.to_string_lossy().as_ref()),
            "{name}: expected {}, got {line}",
            path.display()
        );
    }
}

#[test]
#[ignore = "requires the installed OpenCode CLI"]
fn effective_configuration_is_task_scoped_under_read_only_inspection() {
    let fixture = Fixture::new();

    let baseline_config =
        fixture.text(&mut fixture.command(), &["--standalone", "debug", "config"]);
    assert!(baseline_config.contains("global-sentinel"));
    let baseline_agents =
        fixture.text(&mut fixture.command(), &["--standalone", "debug", "agents"]);
    assert!(baseline_agents.contains("global-sentinel"));

    let isolated_config = fixture.text(
        &mut fixture.isolated(),
        &["--standalone", "debug", "config"],
    );
    assert!(
        !isolated_config.contains("global-sentinel"),
        "global configuration leaked:\n{isolated_config}"
    );
    assert!(isolated_config.contains("task-agent"));
    let isolated_agents = fixture.text(
        &mut fixture.isolated(),
        &["--standalone", "debug", "agents"],
    );
    assert!(!isolated_agents.contains("global-sentinel"));
    assert!(isolated_agents.contains("task-agent"));

    let paths = fixture.text(&mut fixture.isolated(), &["debug", "paths"]);
    assert_paths(&paths, &fixture.root);
}
