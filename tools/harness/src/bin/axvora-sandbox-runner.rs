//! Landlock sandbox runner (Linux): applies the policy to itself, then
//! execs the requested program with inherited stdio. Any failure exits
//! nonzero *without* exec'ing — fail closed by construction.
//!
//! Usage: axvora-sandbox-runner [--read=DIR ...] [--write=DIR ...]
//!        [--network] -- PROGRAM [ARGS...]

#[cfg(all(target_os = "linux", feature = "sandbox-landlock"))]
use std::os::unix::process::CommandExt;
#[cfg(all(target_os = "linux", feature = "sandbox-landlock"))]
use std::path::PathBuf;
#[cfg(all(target_os = "linux", feature = "sandbox-landlock"))]
use std::process::Command;

#[cfg(all(target_os = "linux", feature = "sandbox-landlock"))]
use axvora_harness::sandbox::SandboxPolicy;

#[cfg(not(all(target_os = "linux", feature = "sandbox-landlock")))]
fn main() {
    eprintln!("axvora-sandbox-runner: built without linux landlock support");
    std::process::exit(2);
}

#[cfg(all(target_os = "linux", feature = "sandbox-landlock"))]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut policy = SandboxPolicy::default();
    let mut rest: &[String] = &args;
    while !rest.is_empty() {
        let flag = &rest[0];
        if flag == "--" {
            rest = &rest[1..];
            break;
        } else if let Some(path) = flag.strip_prefix("--read=") {
            policy.read_paths.push(PathBuf::from(path));
        } else if let Some(path) = flag.strip_prefix("--write=") {
            policy.write_paths.push(PathBuf::from(path));
        } else if flag == "--network" {
            policy.network = true;
        } else {
            usage();
        }
        rest = &rest[1..];
    }
    let Some((program, program_args)) = rest.split_first() else {
        usage();
    };
    if let Err(error) = axvora_harness::sandbox::apply_landlock(&policy) {
        eprintln!("axvora-sandbox-runner: sandbox denied: {error}");
        std::process::exit(126);
    }
    let error = Command::new(program).args(program_args).exec();
    eprintln!("axvora-sandbox-runner: exec failed: {error}");
    std::process::exit(127);
}

#[cfg(all(target_os = "linux", feature = "sandbox-landlock"))]
fn usage() -> ! {
    eprintln!(
        "usage: axvora-sandbox-runner [--read=DIR ...] [--write=DIR ...] [--network] -- PROGRAM [ARGS...]"
    );
    std::process::exit(2);
}
