//! Shared fixtures for agent runtime integration tests.

#![allow(dead_code)]

use std::{
    fs,
    path::{Path, PathBuf},
};

use axvora_harness::{
    agents::{AgentId, DiscoveryReport, ModelId, RuntimeHealth, RuntimeId, RuntimeInventory},
    model::{HarnessConfig, HarnessConfigFile, StateDocument},
    store::{self, Harness},
};

/// Parse a harness configuration fixture into the public 0.2.0 shape.
pub fn config(text: &str) -> HarnessConfig {
    config_file(text).to_public()
}

/// Parse a full on-disk harness configuration fixture.
pub fn config_file(text: &str) -> HarnessConfigFile {
    toml::from_str(text).unwrap_or_else(|error| panic!("valid config fixture: {error}"))
}

/// Load the full on-disk config for an opened harness.
pub fn load_config_file(h: &Harness) -> HarnessConfigFile {
    let text = fs::read_to_string(h.harness_dir().join("config.toml"))
        .unwrap_or_else(|error| panic!("read config.toml: {error}"));
    config_file(&text)
}

/// Load the full on-disk state document (includes collaboration/goals).
pub fn load_state_document(h: &Harness) -> StateDocument {
    let text = fs::read_to_string(h.harness_dir().join("state.json"))
        .unwrap_or_else(|error| panic!("read state.json: {error}"));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("parse state.json: {error}"))
}

/// Mutate additive state under the harness lock and persist `state.json`.
pub fn mutate_state_document<R>(
    h: &Harness,
    change: impl FnOnce(&mut StateDocument) -> axvora_harness::Result<R>,
) -> axvora_harness::Result<R> {
    h.with_exclusive_lock(|| {
        let path = h.harness_dir().join("state.json");
        let text = fs::read_to_string(&path)?;
        let mut state: StateDocument = serde_json::from_str(&text)?;
        let result = change(&mut state)?;
        h.write_json("state.json", &state)?;
        Ok(result)
    })
}

/// Discovery report with one available OpenCode-like runtime.
pub fn discovery_with(id: &str, models: &[&str], agents: &[&str]) -> DiscoveryReport {
    DiscoveryReport {
        runtimes: vec![RuntimeInventory {
            id: RuntimeId::new(id.to_owned()).unwrap_or_else(|error| panic!("{error}")),
            kind: "opencode".to_owned(),
            binary: PathBuf::from("opencode"),
            health: RuntimeHealth::Available {
                version: Some("mock".to_owned()),
            },
            version: Some("mock".to_owned()),
            models: models
                .iter()
                .map(|model| ModelId::new(*model).unwrap_or_else(|error| panic!("{error}")))
                .collect(),
            agents: agents
                .iter()
                .map(|agent| AgentId::new(*agent).unwrap_or_else(|error| panic!("{error}")))
                .collect(),
            models_observed: true,
            agents_observed: true,
        }],
        warnings: Vec::new(),
    }
}

/// Initialize a harness project with `config` and return it.
pub fn project(config: &str) -> (tempfile::TempDir, Harness) {
    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
    store::init(directory.path()).unwrap_or_else(|error| panic!("{error}"));
    fs::write(directory.path().join(".harness/config.toml"), config)
        .unwrap_or_else(|error| panic!("{error}"));
    let harness = Harness::open(directory.path()).unwrap_or_else(|error| panic!("{error}"));
    (directory, harness)
}

/// Behavior of the mock OpenCode executable.
#[derive(Clone, Copy, Debug)]
pub enum MockMode {
    Success,
    Failure,
    Sleep,
    NoUsage,
    /// Copy the generated run configuration into `opencode-capture/` before
    /// succeeding, so a test can inspect what the runtime actually received.
    Capture,
}

/// Write an executable mock `opencode` CLI.
pub fn mock_opencode(directory: &Path, mode: MockMode) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let events = "printf '%s\\n' '{\"type\":\"text\",\"sessionID\":\"ses_mock\",\"part\":{\"type\":\"text\",\"text\":\"ok\"}}' '{\"type\":\"step_finish\",\"sessionID\":\"ses_mock\",\"part\":{\"tokens\":{\"input\":1,\"output\":1},\"cost\":0}}'\n";
    let tail = match mode {
        MockMode::Success => format!("{events}exit 0\n"),
        MockMode::Failure => format!("{events}exit 1\n"),
        MockMode::Sleep => {
            "printf '%s' \"$$\" > \"$PWD/agent-sleep.pid\"\nexec /bin/sleep 30\n".to_owned()
        }
        MockMode::NoUsage => {
            "printf '%s\\n' '{\"type\":\"text\",\"sessionID\":\"ses_mock\",\"part\":{\"type\":\"text\",\"text\":\"ok\"}}'\nexit 0\n"
                .to_owned()
        }
        MockMode::Capture => format!(
            "rm -rf \"$PWD/opencode-capture\"\nmkdir -p \"$PWD/opencode-capture\"\ncp -R \"$OPENCODE_CONFIG_DIR\"/. \"$PWD/opencode-capture\"/\nprintf '%s' \"$OPENCODE_CONFIG_CONTENT\" > \"$PWD/opencode-capture/document.json\"\n{events}exit 0\n"
        ),
    };
    let script = format!(
        "#!/bin/sh\ncase \"$1\" in\n  --version) printf 'opencode v0.0.0-mock\\n'; exit 0;;\n  models) printf 'ollama/test:1b\\n'; exit 0;;\nesac\n{tail}"
    );
    let path = directory.join(match mode {
        MockMode::Success => "opencode-success",
        MockMode::Failure => "opencode-failure",
        MockMode::Sleep => "opencode-sleep",
        MockMode::NoUsage => "opencode-no-usage",
        MockMode::Capture => "opencode-capture",
    });
    fs::write(&path, script).unwrap_or_else(|error| panic!("{error}"));
    let mut permissions = fs::metadata(&path)
        .unwrap_or_else(|error| panic!("{error}"))
        .permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&path, permissions).unwrap_or_else(|error| panic!("{error}"));
    path
}
