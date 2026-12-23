//! Read-only discovery of installed runtimes, agent profiles, and models.
//!
//! Discovery is inventory, never authorization: a discovered model is not
//! usable until trusted configuration names it. Every probe is a bounded
//! subprocess with capped output, and probe failure is reported, not guessed.

use std::{
    collections::BTreeSet,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    time::Duration,
};

use crate::{
    model::{HarnessConfigFile, RuntimeSettings},
    opencode,
    subprocess::run_bounded,
};

use super::{
    descriptor::{HealthReason, RuntimeHealth},
    ids::{AgentId, ModelId, RuntimeId},
};

const VERSION_TIMEOUT: Duration = Duration::from_secs(10);
const MODELS_TIMEOUT: Duration = Duration::from_secs(30);
const PROBE_OUTPUT_LIMIT: usize = 1024 * 1024;
const MAX_DISCOVERED_MODELS: usize = 4096;
const MAX_VERSION_BYTES: usize = 128;

/// Inventory observed for one runtime.
#[derive(Clone, Debug)]
pub struct RuntimeInventory {
    pub id: RuntimeId,
    pub kind: String,
    pub binary: PathBuf,
    pub health: RuntimeHealth,
    pub version: Option<String>,
    pub models: Vec<ModelId>,
    pub agents: Vec<AgentId>,
    /// True only when the adapter successfully enumerated models.
    pub models_observed: bool,
    /// True only when the adapter successfully enumerated agent profiles.
    pub agents_observed: bool,
}

/// Everything discovery observed, plus non-fatal diagnostics.
#[derive(Clone, Debug, Default)]
pub struct DiscoveryReport {
    pub runtimes: Vec<RuntimeInventory>,
    pub warnings: Vec<String>,
}

/// Probe configured runtimes, plus the installed OpenCode CLI when no
/// OpenCode-kind runtime is configured.
pub fn discover(config: &HarnessConfigFile, project_root: &Path) -> DiscoveryReport {
    let mut report = DiscoveryReport::default();
    let mut settings: Vec<(RuntimeId, RuntimeSettings)> = Vec::new();
    for (name, runtime) in &config.runtimes {
        match RuntimeId::new(name.clone()) {
            Ok(id) => settings.push((id, runtime.clone())),
            Err(error) => report
                .warnings
                .push(format!("runtime '{name}' is invalid: {error}")),
        }
    }
    if !settings
        .iter()
        .any(|(_, runtime)| runtime.kind == "opencode")
    {
        match RuntimeId::new("opencode") {
            Ok(id) if !settings.iter().any(|(existing, _)| existing == &id) => {
                settings.push((id, RuntimeSettings::default()));
            }
            Ok(_) => {}
            Err(error) => report
                .warnings
                .push(format!("default runtime id is invalid: {error}")),
        }
    }
    settings.sort_by(|left, right| left.0.cmp(&right.0));

    for (id, runtime) in settings {
        if runtime.kind != "opencode" {
            report.runtimes.push(RuntimeInventory {
                id,
                kind: runtime.kind,
                binary: PathBuf::from(runtime.binary),
                health: RuntimeHealth::Unavailable {
                    reason: HealthReason::ProbeFailed,
                },
                version: None,
                models: Vec::new(),
                agents: Vec::new(),
                models_observed: false,
                agents_observed: false,
            });
            continue;
        }
        report.runtimes.push(probe_opencode(
            &id,
            &runtime,
            project_root,
            &mut report.warnings,
        ));
    }
    report
}

fn probe_opencode(
    id: &RuntimeId,
    settings: &RuntimeSettings,
    project_root: &Path,
    warnings: &mut Vec<String>,
) -> RuntimeInventory {
    let binary = Path::new(&settings.binary);
    let mut inventory = RuntimeInventory {
        id: id.clone(),
        kind: settings.kind.clone(),
        binary: binary.to_path_buf(),
        health: RuntimeHealth::Unavailable {
            reason: HealthReason::Disabled,
        },
        version: None,
        models: Vec::new(),
        agents: Vec::new(),
        models_observed: false,
        agents_observed: false,
    };
    if !settings.enabled {
        return inventory;
    }
    let Some(executable) = opencode::resolve_executable(binary, project_root) else {
        inventory.health = RuntimeHealth::Unavailable {
            reason: HealthReason::ExecutableMissing,
        };
        return inventory;
    };
    inventory.binary = executable.clone();

    match run_bounded(
        &executable,
        &["--version"],
        project_root,
        VERSION_TIMEOUT,
        PROBE_OUTPUT_LIMIT,
    ) {
        Ok(output) if output.success && !output.timed_out && !output.overflow => {
            match parse_version(&output.stdout) {
                Some(version) => {
                    inventory.version = Some(version);
                    inventory.health = RuntimeHealth::Available {
                        version: inventory.version.clone(),
                    };
                }
                None => {
                    inventory.health = RuntimeHealth::Unavailable {
                        reason: HealthReason::ProbeFailed,
                    };
                    warnings.push(format!("runtime '{id}' reported an unusable version"));
                }
            }
        }
        Ok(_) => {
            inventory.health = RuntimeHealth::Unavailable {
                reason: HealthReason::ProbeFailed,
            };
            warnings.push(format!("runtime '{id}' version probe failed"));
        }
        Err(_) => {
            inventory.health = RuntimeHealth::Unavailable {
                reason: HealthReason::ProbeFailed,
            };
            warnings.push(format!("runtime '{id}' version probe could not start"));
        }
    }

    if settings.discover_models {
        match probe_models(&executable, project_root) {
            Ok(models) => {
                inventory.models = models;
                inventory.models_observed = true;
            }
            Err(()) => warnings.push(format!(
                "runtime '{id}' model discovery failed or was malformed; inventory ignored"
            )),
        }
    }

    if settings.discover_agents {
        match probe_agents(project_root) {
            Ok(agents) => {
                inventory.agents = agents;
                inventory.agents_observed = true;
            }
            Err(_) => warnings.push(format!("runtime '{id}' agent profile scan failed")),
        }
    }
    inventory
}

/// Enumerate models through the documented `opencode models` command.
// The error is intentionally opaque: discovery failure details are not
// surfaced to avoid leaking subprocess output into the inventory.
#[allow(clippy::result_unit_err)]
pub fn probe_models(binary: &Path, project_root: &Path) -> Result<Vec<ModelId>, ()> {
    let output = run_bounded(
        binary,
        &["models"],
        project_root,
        MODELS_TIMEOUT,
        PROBE_OUTPUT_LIMIT,
    )
    .map_err(|_| ())?;
    if !output.success || output.timed_out || output.overflow {
        return Err(());
    }
    parse_models(&output.stdout)
}

/// Enumerate project-local OpenCode agent profiles.
pub fn probe_agents(project_root: &Path) -> Result<Vec<AgentId>, std::io::Error> {
    discover_project_agents(project_root)
}

fn parse_version(bytes: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?.trim();
    if text.is_empty() || text.len() > MAX_VERSION_BYTES || text.chars().any(char::is_control) {
        return None;
    }
    Some(text.to_owned())
}

/// Parse the documented `opencode models` output: one `provider/model` per line.
fn parse_models(bytes: &[u8]) -> Result<Vec<ModelId>, ()> {
    let text = std::str::from_utf8(bytes).map_err(|_| ())?;
    let mut models = BTreeSet::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let model = ModelId::new(line).map_err(|_| ())?;
        models.insert(model);
        if models.len() > MAX_DISCOVERED_MODELS {
            return Err(());
        }
    }
    Ok(models.into_iter().collect())
}

fn discover_project_agents(project_root: &Path) -> Result<Vec<AgentId>, std::io::Error> {
    let directory = project_root.join(".opencode").join("agents");
    let entries = match fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut agents = BTreeSet::new();
    for entry in entries {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if !file_type.is_file() {
            continue;
        }
        let path = entry.path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("md") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if let Ok(agent) = AgentId::new(stem) {
            agents.insert(agent);
        }
    }
    Ok(agents.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_model_output_and_rejects_malformed_lines() {
        let models = parse_models(b"opencode/mimo-v2.6\nollama/qwen3:8b\n")
            .unwrap_or_else(|()| panic!("valid output"));
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].provider(), "ollama");
        assert!(parse_models(b"not-a-model\n").is_err());
    }

    #[test]
    fn version_output_is_bounded_printable_text() {
        assert_eq!(
            parse_version(b"opencode v2.6.7\n"),
            Some("opencode v2.6.7".to_owned())
        );
        assert_eq!(parse_version(b"\n"), None);
        assert_eq!(parse_version(&[0x01]), None);
    }

    #[test]
    fn project_agent_profiles_are_discovered_from_markdown_files() {
        let temp = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let directory = temp.path().join(".opencode/agents");
        fs::create_dir_all(&directory).unwrap_or_else(|error| panic!("{error}"));
        fs::write(directory.join("reviewer.md"), "---\n---\n")
            .unwrap_or_else(|error| panic!("{error}"));
        fs::write(directory.join("notes.txt"), "ignored").unwrap_or_else(|error| panic!("{error}"));
        let agents = probe_agents(temp.path()).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(agents.len(), 1);
        assert_eq!(agents[0].as_str(), "reviewer");
    }
}
