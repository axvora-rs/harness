//! Executable resolution for the OpenCode CLI.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

/// Whether the configured CLI binary resolves to an executable file.
///
/// This is an availability observation, not an authorization decision.
pub fn executable_available(binary: &Path, project_root: &Path) -> bool {
    resolve_executable(binary, project_root).is_some()
}

/// Resolve a configured binary to an executable path without running it.
///
/// Bare names are searched on `PATH`; paths containing a separator are
/// resolved against the project root. Returns `None` when nothing executable
/// is found (fail closed).
pub fn resolve_executable(binary: &Path, project_root: &Path) -> Option<PathBuf> {
    if binary.components().count() > 1 || binary.is_absolute() {
        let path = if binary.is_absolute() {
            binary.to_path_buf()
        } else {
            project_root.join(binary)
        };
        return executable_file_exists(&path).then_some(path);
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .find_map(|directory| executable_candidate(&directory, binary.as_os_str()))
}

fn executable_candidate(directory: &Path, binary: &OsStr) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let extensions =
            std::env::var_os("PATHEXT").unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".into());
        std::env::split_paths(&extensions)
            .find_map(|extension| {
                let mut name = binary.to_os_string();
                name.push(extension);
                let path = directory.join(name);
                executable_file_exists(&path).then_some(path)
            })
            .or_else(|| {
                let path = directory.join(binary);
                executable_file_exists(&path).then_some(path)
            })
    }
    #[cfg(not(windows))]
    {
        let path = directory.join(binary);
        executable_file_exists(&path).then_some(path)
    }
}

fn executable_file_exists(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        fs::metadata(path)
            .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}
