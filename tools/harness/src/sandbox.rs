//! Smallest enforceable sandbox for spawned stdio plugins.
//!
//! Backend by platform (decision matrix in `docs/harness/security.md`):
//! - **macOS**: Seatbelt via `/usr/bin/sandbox-exec` with a generated
//!   deny-default profile. Writes are confined to `write_paths` (plus
//!   stdio/null), network is denied unless allowed. Read confinement is
//!   *not* claimed on macOS: restricting reads below the system library
//!   directories aborts dyld on current macOS, so reads stay broad
//!   (same posture as Anthropic's sandbox-runtime default).
//! - **Linux** (feature `sandbox-landlock`): Landlock ruleset applied in
//!   the child via the sandbox-runner helper — read confinement to
//!   `read_paths` plus execute/read of the program tree, write confinement
//!   to `write_paths` (always including `/dev/null`, matching macOS), all
//!   TCP connect/bind denied unless network allowed.
//! - **Other platforms / missing feature**: unsupported, fail closed.
//!
//! A sandbox that cannot be applied is an error, never a silent spawn.

#[cfg(target_os = "macos")]
use std::path::Path;
use std::path::PathBuf;

/// Filesystem/network confinement requested for a spawned plugin.
#[derive(Clone, Debug, Default)]
pub struct SandboxPolicy {
    /// Read-confined directories (enforced on Linux; macOS reads broad).
    pub read_paths: Vec<PathBuf>,
    /// Writable directories. Everything else is read-only/denied.
    pub write_paths: Vec<PathBuf>,
    /// Whether outbound/inbound network is permitted.
    pub network: bool,
}

/// Why a sandbox could not be applied.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SandboxError {
    /// No sandbox backend for this platform/feature combination.
    Unsupported,
    /// A policy path is missing, not a directory, or not encodable.
    InvalidPath,
}

impl std::fmt::Display for SandboxError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported => write!(formatter, "no sandbox backend for this platform"),
            Self::InvalidPath => write!(formatter, "sandbox path is invalid"),
        }
    }
}

impl std::error::Error for SandboxError {}

/// Expand CLI sandbox read paths for Linux Landlock.
///
/// Once `AccessFs` is handled, Landlock denies all FS access unless read rules
/// exist. Empty `--sandbox-read` must still allow executing the allowlisted
/// program, so system roots, the resolved program tree, the workdir, and
/// absolute argument parents are merged in. Other platforms keep the caller's
/// paths unchanged (macOS Seatbelt already permits broad reads).
pub fn effective_read_paths(
    policy_reads: &[PathBuf],
    program: &std::path::Path,
    args: &[&str],
    workdir: Option<&std::path::Path>,
) -> Vec<PathBuf> {
    #[cfg(all(target_os = "linux", feature = "sandbox-landlock"))]
    {
        let mut read_paths = policy_reads.to_vec();
        for root in ["/usr", "/bin", "/lib", "/lib64", "/etc", "/dev"] {
            let path = PathBuf::from(root);
            if path.is_dir() {
                read_paths.push(path);
            }
        }
        if let Some(resolved) = crate::plugin_policy::resolve_program(program)
            && let Some(parent) = resolved.parent()
        {
            read_paths.push(parent.to_path_buf());
        }
        if let Some(workdir) = workdir
            && workdir.is_dir()
        {
            read_paths.push(workdir.to_path_buf());
        }
        for arg in args {
            let arg_path = std::path::Path::new(arg);
            if !arg_path.is_absolute() {
                continue;
            }
            if let Ok(canonical_arg) = arg_path.canonicalize()
                && let Some(parent) = canonical_arg.parent()
            {
                read_paths.push(parent.to_path_buf());
            } else if let Some(parent) = arg_path.parent()
                && parent.is_dir()
            {
                read_paths.push(parent.to_path_buf());
            }
        }
        read_paths.sort();
        read_paths.dedup();
        read_paths
    }
    #[cfg(not(all(target_os = "linux", feature = "sandbox-landlock")))]
    {
        let _ = (program, args, workdir);
        policy_reads.to_vec()
    }
}

/// Expand CLI sandbox write paths for Linux Landlock.
///
/// macOS Seatbelt always allows writes to `/dev/null|stdout|stderr`. Landlock
/// has no such default, so shell plugins that redirect to `/dev/null` exit
/// immediately. Merge `/dev/null` only (stable char device; `/dev/stdout` and
/// `/dev/stderr` are process-relative and must not be resolved in the parent).
/// Other platforms leave caller paths unchanged.
pub fn effective_write_paths(policy_writes: &[PathBuf]) -> Vec<PathBuf> {
    #[cfg(all(target_os = "linux", feature = "sandbox-landlock"))]
    {
        let mut write_paths = policy_writes.to_vec();
        let null_device = PathBuf::from("/dev/null");
        if null_device.exists() {
            write_paths.push(null_device);
        }
        write_paths.sort();
        write_paths.dedup();
        write_paths
    }
    #[cfg(not(all(target_os = "linux", feature = "sandbox-landlock")))]
    {
        policy_writes.to_vec()
    }
}

/// Canonicalize policy paths; any failure denies the spawn (fail closed).
///
/// Directories become path-beneath trees; files and device nodes (e.g.
/// `/dev/null`) become single-node Landlock rules. Successful `canonicalize`
/// is the existence gate for every entry.
pub fn canonicalize_paths(paths: &[PathBuf]) -> Result<Vec<PathBuf>, SandboxError> {
    let mut out = Vec::with_capacity(paths.len());
    for path in paths {
        out.push(path.canonicalize().map_err(|_| SandboxError::InvalidPath)?);
    }
    Ok(out)
}

/// Escape a path for an SBPL double-quoted string; rejects characters
/// that cannot be represented safely.
#[cfg(target_os = "macos")]
fn sbpl_literal(path: &Path) -> Result<String, SandboxError> {
    let text = path.to_str().ok_or(SandboxError::InvalidPath)?;
    if text
        .chars()
        .any(|c| c == '"' || c == '\\' || c.is_control())
    {
        return Err(SandboxError::InvalidPath);
    }
    Ok(format!("\"{text}\""))
}

/// Generate the deny-default Seatbelt profile for `policy` with already
/// canonicalized write paths. Empirically verified on macOS 26/27 with
/// python3 and `/bin/echo` children (write + network denial, allowed
/// writes succeed).
#[cfg(target_os = "macos")]
pub fn macos_profile(
    policy: &SandboxPolicy,
    write_paths: &[PathBuf],
) -> Result<String, SandboxError> {
    let mut write_rules = String::from(
        "(allow file-write* (literal \"/dev/null\") (literal \"/dev/stdout\") (literal \"/dev/stderr\")",
    );
    for path in write_paths {
        write_rules.push_str(&format!(" (subpath {})", sbpl_literal(path)?));
    }
    write_rules.push(')');
    let network_rule = if policy.network {
        "(allow network*)"
    } else {
        "(deny network*)"
    };
    Ok(format!(
        "(version 1)\n\
         (deny default)\n\
         (allow process-exec)\n\
         (allow process-fork)\n\
         (allow sysctl-read)\n\
         (allow user-preference-read)\n\
         (allow mach-lookup)\n\
         (allow file-read*)\n\
         {write_rules}\n\
         (allow signal (target same-sandbox))\n\
         (allow process-info* (target same-sandbox))\n\
         {network_rule}\n"
    ))
}

/// Whether this build has a sandbox backend for the current platform.
pub const fn backend_available() -> bool {
    cfg!(target_os = "macos") || cfg!(all(target_os = "linux", feature = "sandbox-landlock"))
}

/// Linux Landlock application in the child between fork and exec.
/// Errors abort the exec (fail closed). Compiled only on Linux with the
/// `sandbox-landlock` feature; compile-checked for
/// `x86_64-unknown-linux-gnu`, runtime-tested only on Linux CI.
#[cfg(all(target_os = "linux", feature = "sandbox-landlock"))]
pub fn apply_landlock(
    policy: &SandboxPolicy,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    use landlock::{
        ABI, Access, AccessFs, AccessNet, CompatLevel, Compatible, Ruleset, RulesetAttr,
        RulesetCreatedAttr, RulesetStatus,
    };
    let abi = ABI::V4;
    let mut ruleset = Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessFs::from_all(abi))?;
    if !policy.network {
        ruleset = ruleset.handle_access(AccessNet::from_all(abi))?;
    }
    let mut created = ruleset.create()?;
    if !policy.read_paths.is_empty() {
        created = created.add_rules(landlock::path_beneath_rules(
            &policy.read_paths,
            AccessFs::from_read(abi),
        ))?;
    }
    if !policy.write_paths.is_empty() {
        created = created.add_rules(landlock::path_beneath_rules(
            &policy.write_paths,
            AccessFs::from_write(abi),
        ))?;
    }
    let status = created.restrict_self()?;
    if status.ruleset == RulesetStatus::NotEnforced {
        return Err("landlock ruleset not enforced".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_profile_denies_network_and_confines_writes() -> Result<(), SandboxError> {
        let policy = SandboxPolicy {
            write_paths: vec![PathBuf::from("/tmp")],
            network: false,
            ..SandboxPolicy::default()
        };
        let profile = macos_profile(&policy, &[PathBuf::from("/tmp")])?;
        assert!(profile.contains("(deny default)"));
        assert!(profile.contains("(deny network*)"));
        assert!(profile.contains("(subpath \"/tmp\")"));
        assert!(profile.contains("(allow file-read*)"));
        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_profile_rejects_unencodable_paths() {
        let policy = SandboxPolicy::default();
        let bad = PathBuf::from("/tmp/with\"quote");
        assert_eq!(
            macos_profile(&policy, std::slice::from_ref(&bad)),
            Err(SandboxError::InvalidPath)
        );
    }

    #[test]
    fn missing_path_is_invalid() {
        assert_eq!(
            canonicalize_paths(&[PathBuf::from("/definitely/not/here")]),
            Err(SandboxError::InvalidPath)
        );
    }

    #[test]
    fn null_device_canonicalizes() {
        match canonicalize_paths(&[PathBuf::from("/dev/null")]) {
            Ok(paths) => {
                assert_eq!(paths.len(), 1);
                assert!(paths[0].ends_with("null"));
            }
            Err(error) => panic!("/dev/null must canonicalize: {error}"),
        }
    }
}
