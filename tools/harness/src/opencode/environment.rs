//! Isolated OpenCode environment and state directories for local-only runs.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Map;

use super::OpenCodeDataPolicy;
use super::config::OpenCodeConfig;
use super::error::OpenCodeError;
use super::{MAX_AGENT_PROFILE_BYTES, NEXT_CONFIG_DIRECTORY};

pub(super) fn remove_config_directory(directory: &Option<PathBuf>) {
    if let Some(directory) = directory {
        let _ = fs::remove_dir_all(directory);
    }
}

/// Inherit the caller's OpenCode installation for an explicitly authorized
/// external run.
///
/// Provider credentials are resolved by OpenCode from the caller's own
/// environment; this adapter neither reads nor persists them. Project-level
/// configuration and plugins stay disabled so the run is governed by the
/// global installation plus the explicit arguments, not by repository hooks.
pub(super) fn configure_external_environment(command: &mut Command) {
    command
        .env("OPENCODE_CONFIG_PROJECT_DISABLE", "1")
        .env("OPENCODE_DISABLE_CLAUDE_CODE", "1")
        .env("OPENCODE_DISABLE_CLAUDE_CODE_SKILLS", "1");
}

pub(super) fn configure_local_environment(
    command: &mut Command,
    config: &OpenCodeConfig,
) -> Result<PathBuf, OpenCodeError> {
    ensure_no_system_configuration()?;
    let harness_root = config.project_root.join(".harness");
    ensure_real_directory(&harness_root)?;
    let state_root_path = harness_root.join("opencode");
    ensure_real_directory(&state_root_path)?;
    let state_root = fs::canonicalize(state_root_path).map_err(OpenCodeError::StateDirectory)?;
    if !state_root.starts_with(&config.project_root) {
        return Err(OpenCodeError::InvalidStateDirectory);
    }
    restrict_state_directory_permissions(&state_root)?;

    let home = state_root.join("home");
    let config_home = state_root.join("config");
    let data_home = state_root.join("data");
    let cache_home = state_root.join("cache");
    let state_home = state_root.join("state");
    for path in [&home, &config_home, &data_home, &cache_home, &state_home] {
        ensure_real_directory(path)?;
        let resolved_path = fs::canonicalize(path).map_err(OpenCodeError::StateDirectory)?;
        if !resolved_path.starts_with(&state_root) {
            return Err(OpenCodeError::InvalidStateDirectory);
        }
        restrict_state_directory_permissions(&resolved_path)?;
    }

    let config_directory = create_run_config_directory(&state_root, config)?;

    let (provider_id, provider_name, provider_prefix) = match config.data_policy {
        Some(OpenCodeDataPolicy::LocalOllama) => ("ollama", "Ollama", "ollama/"),
        Some(OpenCodeDataPolicy::LocalUnsloth) => ("unsloth", "Unsloth", "unsloth/"),
        Some(OpenCodeDataPolicy::ExternalAuthorized) | None => {
            return Err(OpenCodeError::InvalidConfig);
        }
    };
    let model_id = config
        .model
        .strip_prefix(provider_prefix)
        .ok_or(OpenCodeError::InvalidConfig)?;
    let mut models = Map::new();
    models.insert(model_id.to_owned(), serde_json::json!({"name": model_id}));
    let mut agents = Map::new();
    if let Some(agent) = &config.agent {
        agents.insert(
            agent.clone(),
            serde_json::json!({"model": {"providerID": provider_id, "model": model_id}}),
        );
    }
    let provider_config = serde_json::json!({
        "$schema": "https://opencode.ai/config.json",
        "model": config.model,
        "providers": {
            (provider_id): {
                "name": provider_name,
                "package": "@opencode/ai/providers/openai-compatible",
                "settings": {"baseURL": format!("{}/v1", config.endpoint.trim_end_matches('/'))},
                "models": models
            }
        },
        "agents": agents,
        "mcp": {"servers": {}},
        "plugins": []
    });
    let provider_config = match serde_json::to_string(&provider_config) {
        Ok(config) => config,
        Err(_) => {
            let _ = fs::remove_dir_all(&config_directory);
            return Err(OpenCodeError::InvalidConfig);
        }
    };

    command.env_clear();
    for name in ["PATH", "TMPDIR", "TMP", "TEMP", "LANG", "LC_ALL", "TERM"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    #[cfg(windows)]
    for name in ["SYSTEMROOT", "WINDIR"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", &config_home)
        .env("XDG_DATA_HOME", &data_home)
        .env("XDG_CACHE_HOME", &cache_home)
        .env("XDG_STATE_HOME", &state_home)
        .env("APPDATA", config_home.join("appdata"))
        .env("LOCALAPPDATA", data_home.join("local"))
        .env("USERPROFILE", &home)
        .env("OPENCODE_CONFIG_CONTENT", provider_config)
        .env("OPENCODE_CONFIG_DIR", &config_directory)
        .env("OPENCODE_CONFIG_PROJECT_DISABLE", "1")
        .env("OPENCODE_DISABLE_CLAUDE_CODE", "1")
        .env("OPENCODE_DISABLE_CLAUDE_CODE_SKILLS", "1");
    Ok(config_directory)
}

fn ensure_real_directory(path: &Path) -> Result<(), OpenCodeError> {
    loop {
        match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                return Err(OpenCodeError::InvalidStateDirectory);
            }
            Ok(_) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => match fs::create_dir(path) {
                Ok(()) => return Ok(()),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(OpenCodeError::StateDirectory(error)),
            },
            Err(error) => return Err(OpenCodeError::StateDirectory(error)),
        }
    }
}

#[cfg(unix)]
fn restrict_state_directory_permissions(path: &Path) -> Result<(), OpenCodeError> {
    use std::os::unix::fs::PermissionsExt;

    let mut permissions = fs::metadata(path)
        .map_err(OpenCodeError::StateDirectory)?
        .permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(path, permissions).map_err(OpenCodeError::StateDirectory)
}

#[cfg(not(unix))]
fn restrict_state_directory_permissions(_path: &Path) -> Result<(), OpenCodeError> {
    Ok(())
}

fn ensure_no_system_configuration() -> Result<(), OpenCodeError> {
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        return Err(OpenCodeError::UnsupportedPlatform);
    }

    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    {
        #[cfg(target_os = "macos")]
        let system_directory = PathBuf::from("/Library/Application Support/opencode");
        #[cfg(target_os = "linux")]
        let system_directory = PathBuf::from("/etc/opencode");
        #[cfg(windows)]
        let system_directory = PathBuf::from(r"C:\ProgramData\opencode");

        if system_directory_has_configuration(&system_directory)? {
            return Err(OpenCodeError::SystemConfiguration);
        }

        #[cfg(target_os = "macos")]
        {
            let managed_preferences = PathBuf::from("/Library/Managed Preferences");
            if path_is_present_fail_closed(&managed_preferences.join("ai.opencode.managed.plist"))?
            {
                return Err(OpenCodeError::SystemConfiguration);
            }
            let username = current_username().map_err(OpenCodeError::SystemConfigurationCheck)?;
            let user_managed_config = managed_preferences
                .join(username)
                .join("ai.opencode.managed.plist");
            if path_is_present_fail_closed(&user_managed_config)? {
                return Err(OpenCodeError::SystemConfiguration);
            }
        }
        Ok(())
    }
}

#[cfg(any(target_os = "macos", all(test, unix)))]
pub(super) fn path_is_present_fail_closed(path: &Path) -> Result<bool, OpenCodeError> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(OpenCodeError::StateDirectory(error)),
    }
}

pub(super) fn system_directory_has_configuration(path: &Path) -> Result<bool, OpenCodeError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(OpenCodeError::StateDirectory(error)),
    };
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Ok(true);
    }

    let mut entries = fs::read_dir(path).map_err(OpenCodeError::StateDirectory)?;
    Ok(entries
        .next()
        .transpose()
        .map_err(OpenCodeError::StateDirectory)?
        .is_some())
}

#[cfg(target_os = "macos")]
fn current_username() -> io::Result<OsString> {
    use std::path::Component;

    let output = Command::new("/usr/bin/id").arg("-un").output()?;
    if !output.status.success() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "could not resolve the current macOS user",
        ));
    }
    let username = String::from_utf8(output.stdout)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let username = username.trim();
    let mut components = Path::new(username).components();
    if !matches!(components.next(), Some(Component::Normal(_))) || components.next().is_some() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the resolved macOS username is not a single path component",
        ));
    }
    Ok(OsString::from(username))
}

fn create_run_config_directory(
    state_root: &Path,
    config: &OpenCodeConfig,
) -> Result<PathBuf, OpenCodeError> {
    let run_id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| OpenCodeError::InvalidConfig)?
        .as_nanos();
    let counter = NEXT_CONFIG_DIRECTORY.fetch_add(1, Ordering::Relaxed);
    let directory = state_root.join(format!(
        "run-config-{}-{run_id}-{counter}",
        std::process::id()
    ));
    fs::create_dir(&directory).map_err(OpenCodeError::StateDirectory)?;
    if !fs::canonicalize(&directory)
        .map_err(OpenCodeError::StateDirectory)?
        .starts_with(state_root)
    {
        let _ = fs::remove_dir_all(&directory);
        return Err(OpenCodeError::InvalidStateDirectory);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(&directory)
            .map_err(OpenCodeError::StateDirectory)?
            .permissions();
        permissions.set_mode(0o700);
        fs::set_permissions(&directory, permissions).map_err(OpenCodeError::StateDirectory)?;
    }

    let result = (|| {
        let agents_directory = directory.join("agents");
        fs::create_dir(&agents_directory).map_err(OpenCodeError::StateDirectory)?;
        if let Some(agent) = &config.agent {
            let source = config
                .project_root
                .join(".opencode")
                .join("agents")
                .join(format!("{agent}.md"));
            if source.exists() {
                let source = fs::canonicalize(source).map_err(OpenCodeError::AgentProfile)?;
                if !source.starts_with(&config.project_root) {
                    return Err(OpenCodeError::InvalidAgentProfile);
                }
                let metadata = fs::metadata(&source).map_err(OpenCodeError::AgentProfile)?;
                if metadata.len() > MAX_AGENT_PROFILE_BYTES {
                    return Err(OpenCodeError::AgentProfileTooLarge);
                }
                let destination = agents_directory.join(format!("{agent}.md"));
                let mut profile = Vec::new();
                fs::File::open(source)
                    .map_err(OpenCodeError::AgentProfile)?
                    .take(MAX_AGENT_PROFILE_BYTES + 1)
                    .read_to_end(&mut profile)
                    .map_err(OpenCodeError::AgentProfile)?;
                if profile.len() as u64 > MAX_AGENT_PROFILE_BYTES {
                    return Err(OpenCodeError::AgentProfileTooLarge);
                }
                fs::write(destination, profile).map_err(OpenCodeError::AgentProfile)?;
            }
        }
        Ok(())
    })();
    if let Err(error) = result {
        let _ = fs::remove_dir_all(&directory);
        return Err(error);
    }
    Ok(directory)
}
