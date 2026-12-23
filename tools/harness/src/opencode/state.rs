//! Isolated OpenCode state directories and run-scoped configuration folders.
//!
//! Every directory lives under `<project>/.harness/opencode`, is created as a
//! real directory (never a symlink), is restricted to the owner, and is
//! removed when the run finishes. The caller's global OpenCode configuration is
//! never written or removed.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[cfg(target_os = "macos")]
use std::ffi::OsString;
#[cfg(target_os = "macos")]
use std::process::Command;

use super::config::OpenCodeConfig;
use super::error::OpenCodeError;
use super::{MAX_AGENT_PROFILE_BYTES, NEXT_CONFIG_DIRECTORY};

/// Prefix of a per-run configuration directory.
pub(super) const RUN_CONFIG_PREFIX: &str = "run-config-";

/// Default age after which a crashed run's directory is reclaimed.
///
/// Twice the maximum execution timeout, so a live run can never be mistaken
/// for a crashed one.
pub(super) const STALE_RUN_RETENTION: Duration = Duration::from_secs(48 * 60 * 60);

/// Owner-only state directories for one run.
pub(super) struct StateDirectories {
    pub root: PathBuf,
    pub home: PathBuf,
    pub config: PathBuf,
    pub data: PathBuf,
    pub cache: PathBuf,
    pub state: PathBuf,
}

pub(super) fn remove_config_directory(directory: &Option<PathBuf>) {
    if let Some(directory) = directory {
        let _ = fs::remove_dir_all(directory);
    }
}

/// Create and validate the isolated state tree below the project root.
pub(super) fn prepare_state_directories(
    config: &OpenCodeConfig,
) -> Result<StateDirectories, OpenCodeError> {
    let harness_root = config.project_root.join(".harness");
    ensure_real_directory(&harness_root)?;
    let state_root_path = harness_root.join("opencode");
    ensure_real_directory(&state_root_path)?;
    let state_root = fs::canonicalize(state_root_path).map_err(OpenCodeError::StateDirectory)?;
    let project_root =
        fs::canonicalize(&config.project_root).map_err(OpenCodeError::ProjectRoot)?;
    if !state_root.starts_with(&project_root) {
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
    Ok(StateDirectories {
        root: state_root,
        home,
        config: config_home,
        data: data_home,
        cache: cache_home,
        state: state_home,
    })
}

/// Remove run directories left behind by crashed processes.
///
/// The run timestamp is part of the directory name, so recovery is
/// deterministic. A directory is reclaimed only when it is older than the
/// retention window, owned by the same user as the state root, and its owning
/// process is provably gone. A live (or unverifiable) owner is always kept:
/// deleting an active run would corrupt a running agent.
pub(super) fn recover_stale_run_directories(state_root: &Path, retention: Duration) -> usize {
    let Ok(now) = unix_nanos() else {
        return 0;
    };
    let Ok(entries) = fs::read_dir(state_root) else {
        return 0;
    };
    let retention = retention.as_nanos();
    let mut removed = 0;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let Some((pid, run_id)) = run_id_from_name(name) else {
            continue;
        };
        if now.saturating_sub(run_id) <= retention {
            continue;
        }
        if process_is_alive(pid) || !owned_by(state_root, &entry) {
            continue;
        }
        if entry.file_type().is_ok_and(|kind| kind.is_dir())
            && fs::remove_dir_all(entry.path()).is_ok()
        {
            removed += 1;
        }
    }
    removed
}

/// Whether a process that owns a run directory still exists.
///
/// Conservative by construction: when liveness cannot be determined the
/// answer is `true`, so recovery keeps the directory.
fn process_is_alive(pid: u32) -> bool {
    if pid == 0 {
        return true;
    }
    #[cfg(target_os = "linux")]
    {
        return Path::new(&format!("/proc/{pid}")).exists();
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        // `kill -0` probes existence and permission without signalling.
        !matches!(
            std::process::Command::new("kill")
                .arg("-0")
                .arg(pid.to_string())
                .status(),
            Ok(status) if !status.success()
        )
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        true
    }
}

/// Whether the run directory belongs to the same user as the state root.
///
/// A directory owned by someone else is never removed, even when stale.
fn owned_by(state_root: &Path, entry: &fs::DirEntry) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let (Ok(root), Ok(run)) = (fs::metadata(state_root), entry.metadata()) else {
            return false;
        };
        root.uid() == run.uid()
    }
    #[cfg(not(unix))]
    {
        let _ = (state_root, entry);
        false
    }
}

fn run_id_from_name(name: &str) -> Option<(u32, u128)> {
    let rest = name.strip_prefix(RUN_CONFIG_PREFIX)?;
    let mut parts = rest.split('-');
    let pid = parts.next()?.parse::<u32>().ok()?;
    let run_id = parts.next()?.parse::<u128>().ok()?;
    Some((pid, run_id))
}

/// Write the bounded configuration document with owner-only permissions.
pub(super) fn write_config_document(
    directory: &Path,
    content: &str,
) -> Result<PathBuf, OpenCodeError> {
    let path = directory.join("opencode.json");
    fs::write(&path, content).map_err(OpenCodeError::StateDirectory)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(&path)
            .map_err(OpenCodeError::StateDirectory)?
            .permissions();
        permissions.set_mode(0o600);
        fs::set_permissions(&path, permissions).map_err(OpenCodeError::StateDirectory)?;
    }
    Ok(path)
}

fn unix_nanos() -> Result<u128, OpenCodeError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .map_err(|_| OpenCodeError::InvalidConfig)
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

pub(super) fn ensure_no_system_configuration() -> Result<(), OpenCodeError> {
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

/// Create the unique per-run configuration directory and agent profile.
pub(super) fn create_run_config_directory(
    state_root: &Path,
    config: &OpenCodeConfig,
) -> Result<PathBuf, OpenCodeError> {
    let run_id = unix_nanos()?;
    let counter = NEXT_CONFIG_DIRECTORY.fetch_add(1, Ordering::Relaxed);
    let directory = state_root.join(format!(
        "{RUN_CONFIG_PREFIX}{}-{run_id}-{counter}",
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
