//! Admission policy for external stdio plugins.
//!
//! A [`PluginPolicy`] is checked *before* any plugin process is spawned
//! (see `StdioPlugin::spawn_with_policy`): the resolved program must be on
//! an explicit allowlist, and the manifest presented for negotiation must
//! advertise every capability the policy requires. Deny by default: an
//! empty allowlist admits nothing, an unresolvable program is denied, and
//! a capability mismatch is denied before the process ever starts.
//!
//! This gate only decides admission; it does not sandbox a running plugin.
//! Filesystem/network/process restrictions remain the execution backend's
//! responsibility (see `docs/harness/security.md`).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::contracts::{Capability, CapabilityManifest};

/// Why a plugin spawn was denied. Messages carry no paths or payloads.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PolicyDenial {
    /// Program is not on the allowlist (or could not be resolved).
    ProgramNotAllowed,
    /// Manifest does not advertise policy-required capabilities.
    MissingCapabilities(BTreeSet<Capability>),
}

impl std::fmt::Display for PolicyDenial {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ProgramNotAllowed => write!(formatter, "plugin program is not allowlisted"),
            Self::MissingCapabilities(capabilities) => {
                write!(
                    formatter,
                    "manifest lacks required capabilities: {capabilities:?}"
                )
            }
        }
    }
}

impl std::error::Error for PolicyDenial {}

/// Deny-by-default admission policy for spawning external plugins.
#[derive(Clone, Debug, Default)]
pub struct PluginPolicy {
    allowed_programs: Vec<PathBuf>,
    required_capabilities: BTreeSet<Capability>,
}

impl PluginPolicy {
    /// Create a policy admitting only `allowed_programs`.
    pub fn new(allowed_programs: impl IntoIterator<Item = PathBuf>) -> Self {
        Self {
            allowed_programs: allowed_programs.into_iter().collect(),
            required_capabilities: BTreeSet::new(),
        }
    }

    /// Require that negotiated manifests advertise these capabilities.
    pub fn require_capabilities(mut self, required: impl IntoIterator<Item = Capability>) -> Self {
        self.required_capabilities.extend(required);
        self
    }

    /// Whether `program` (resolved against PATH when bare) is allowlisted.
    pub fn allows_program(&self, program: &Path) -> bool {
        let Some(resolved) = resolve_program(program) else {
            return false;
        };
        self.allowed_programs
            .iter()
            .filter_map(|allowed| resolve_program(allowed))
            .any(|allowed| allowed == resolved)
    }

    /// Check program allowlist and required capabilities. Both must pass.
    pub fn check(&self, program: &Path, manifest: &CapabilityManifest) -> Result<(), PolicyDenial> {
        if !self.allows_program(program) {
            return Err(PolicyDenial::ProgramNotAllowed);
        }
        let missing: BTreeSet<_> = self
            .required_capabilities
            .iter()
            .copied()
            .filter(|capability| !manifest.supports(*capability))
            .collect();
        if missing.is_empty() {
            Ok(())
        } else {
            Err(PolicyDenial::MissingCapabilities(missing))
        }
    }
}

/// Resolve a program to a canonical path: absolute/relative paths via the
/// filesystem, bare names via PATH. `None` when not found (fail closed).
pub(crate) fn resolve_program(program: &Path) -> Option<PathBuf> {
    if program.components().count() > 1 || program.is_absolute() {
        return program.canonicalize().ok();
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(program);
        if candidate.is_file() {
            return candidate.canonicalize().ok();
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_allowlist_denies_everything() {
        let policy = PluginPolicy::default();
        let manifest = CapabilityManifest::new([Capability::Cancellation]);
        assert_eq!(
            policy.check(Path::new("python3"), &manifest),
            Err(PolicyDenial::ProgramNotAllowed)
        );
    }

    #[test]
    fn unresolvable_program_is_denied() {
        let policy = PluginPolicy::new([PathBuf::from("/definitely/not/a/plugin")]);
        assert!(!policy.allows_program(Path::new("/definitely/not/a/plugin")));
    }

    #[test]
    fn required_capabilities_must_be_advertised() {
        // /bin/sh exists on macOS and Linux alike (python3 may not).
        let policy = PluginPolicy::new([PathBuf::from("/bin/sh")])
            .require_capabilities([Capability::FilesystemAccess]);
        let manifest = CapabilityManifest::new([Capability::Cancellation]);
        assert_eq!(
            policy.check(Path::new("/bin/sh"), &manifest),
            Err(PolicyDenial::MissingCapabilities(
                [Capability::FilesystemAccess].into_iter().collect()
            ))
        );
    }
}
