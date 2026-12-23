//! Shared bounded-subprocess primitives.
//!
//! Both the agent runtime adapter and read-only discovery probes need the same
//! guarantees: no inherited stdin, byte-capped output, a deadline, process-group
//! termination, and no orphaned readers. Keeping one implementation prevents
//! two subtly different execution pipelines.

use std::{
    io::{self, Read},
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// Spawn one reader thread that caps output at `limit` bytes.
pub(crate) fn spawn_reader<R>(
    mut reader: R,
    limit: usize,
    overflow: Arc<AtomicBool>,
) -> io::Result<JoinHandle<io::Result<Vec<u8>>>>
where
    R: Read + Send + 'static,
{
    thread::Builder::new()
        .name("axvora-subprocess-output".to_owned())
        .spawn(move || {
            let mut bytes = Vec::new();
            reader
                .by_ref()
                .take(limit as u64 + 1)
                .read_to_end(&mut bytes)?;
            if bytes.len() > limit {
                overflow.store(true, Ordering::Relaxed);
            }
            Ok(bytes)
        })
}

/// Join a reader thread without panicking on a poisoned result.
pub(crate) fn join_reader(reader: Option<JoinHandle<io::Result<Vec<u8>>>>) -> io::Result<Vec<u8>> {
    reader
        .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "output reader missing"))?
        .join()
        .map_err(|_| io::Error::other("output reader panicked"))?
}

/// Put the child into its own process group so the whole tree can be stopped.
pub(crate) fn configure_process_group(command: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
}

/// Terminate the child's process group and reap the direct child.
///
/// Returns whether cleanup was confirmed. On Unix the group must be empty;
/// on other platforms the child must at least have been reaped.
pub(crate) fn terminate(child: &mut Child) -> bool {
    #[cfg(unix)]
    let termination_confirmed = {
        let process_group_id = child.id();
        let process_group = format!("-{process_group_id}");
        let _ = Command::new("/bin/kill")
            .arg("-TERM")
            .arg("--")
            .arg(&process_group)
            .stderr(Stdio::null())
            .status()
            .is_ok();
        let _ = child.kill();
        let child_reaped = child.wait().is_ok();
        if child_reaped {
            thread::sleep(Duration::from_millis(100));
        }
        let mut group_empty = unix_process_group_empty(process_group_id).unwrap_or(false);
        if !group_empty {
            let _ = Command::new("/bin/kill")
                .arg("-KILL")
                .arg("--")
                .arg(&process_group)
                .stderr(Stdio::null())
                .status();
            let deadline = Instant::now() + Duration::from_secs(1);
            while Instant::now() < deadline {
                group_empty = unix_process_group_empty(process_group_id).unwrap_or(false);
                if group_empty {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
        }
        child_reaped && group_empty
    };
    #[cfg(windows)]
    let termination_confirmed = Command::new("taskkill")
        .args(["/PID", &child.id().to_string(), "/T", "/F"])
        .status()
        .is_ok_and(|status| status.success());
    #[cfg(not(any(unix, windows)))]
    let termination_confirmed = true;
    #[cfg(not(unix))]
    let child_reaped = {
        let _ = child.kill();
        child.wait().is_ok()
    };
    #[cfg(unix)]
    {
        termination_confirmed
    }
    #[cfg(not(unix))]
    {
        termination_confirmed && child_reaped
    }
}

/// Whether a Unix process group has no members left.
#[cfg(unix)]
pub(crate) fn unix_process_group_empty(process_group_id: u32) -> Option<bool> {
    let processes = Command::new("/bin/ps")
        .args(["-A", "-o", "pgid="])
        .output()
        .ok()?;
    if !processes.status.success() {
        return None;
    }
    let groups = String::from_utf8(processes.stdout).ok()?;
    Some(
        !groups
            .split_ascii_whitespace()
            .any(|group| group.parse::<u32>().ok() == Some(process_group_id)),
    )
}

/// Result of a bounded one-shot command.
#[derive(Debug)]
pub(crate) struct BoundedOutput {
    #[allow(dead_code)]
    pub status: Option<i32>,
    pub success: bool,
    pub stdout: Vec<u8>,
    #[allow(dead_code)]
    pub stderr: Vec<u8>,
    pub timed_out: bool,
    pub overflow: bool,
}

/// Run `program` with `args` in `cwd`, bounded by a deadline and output cap.
///
/// A timeout or output overflow terminates the process group before returning;
/// the result reports which limit was hit instead of silently truncating.
pub(crate) fn run_bounded(
    program: &Path,
    args: &[&str],
    cwd: &Path,
    timeout: Duration,
    limit: usize,
) -> io::Result<BoundedOutput> {
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    configure_process_group(&mut command);
    let mut child = command.spawn()?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "stdout pipe missing"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "stderr pipe missing"))?;
    let stdout_overflow = Arc::new(AtomicBool::new(false));
    let stderr_overflow = Arc::new(AtomicBool::new(false));
    let stdout_reader = spawn_reader(stdout, limit, Arc::clone(&stdout_overflow))?;
    let stderr_reader = match spawn_reader(stderr, limit, Arc::clone(&stderr_overflow)) {
        Ok(reader) => reader,
        Err(error) => {
            terminate(&mut child);
            return Err(error);
        }
    };

    let deadline = Instant::now() + timeout;
    let mut status: Option<ExitStatus> = None;
    let mut timed_out = false;
    loop {
        if stdout_overflow.load(Ordering::Relaxed) || stderr_overflow.load(Ordering::Relaxed) {
            terminate(&mut child);
            break;
        }
        match child.try_wait()? {
            Some(exit) => {
                status = Some(exit);
                break;
            }
            None if Instant::now() >= deadline => {
                terminate(&mut child);
                timed_out = true;
                break;
            }
            None => thread::sleep(Duration::from_millis(10)),
        }
    }

    let stdout = join_reader(Some(stdout_reader))?;
    let stderr = join_reader(Some(stderr_reader))?;
    Ok(BoundedOutput {
        status: status.and_then(|status| status.code()),
        success: status.is_some_and(|status| status.success()),
        stdout,
        stderr,
        timed_out,
        overflow: stdout_overflow.load(Ordering::Relaxed)
            || stderr_overflow.load(Ordering::Relaxed),
    })
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;

    use super::*;

    fn executable(dir: &Path, name: &str, body: &str) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;

        let path = dir.join(name);
        fs::write(&path, body).unwrap_or_else(|error| panic!("write {name}: {error}"));
        let mut permissions = fs::metadata(&path)
            .unwrap_or_else(|error| panic!("metadata {name}: {error}"))
            .permissions();
        permissions.set_mode(0o700);
        fs::set_permissions(&path, permissions)
            .unwrap_or_else(|error| panic!("chmod {name}: {error}"));
        path
    }

    #[test]
    fn captures_bounded_output() {
        let temp = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let program = executable(
            temp.path(),
            "probe",
            "#!/bin/sh\nprintf 'out'\nprintf 'err' >&2\n",
        );
        let output = run_bounded(&program, &[], temp.path(), Duration::from_secs(5), 1024)
            .unwrap_or_else(|error| panic!("{error}"));
        assert!(output.success);
        assert_eq!(output.stdout, b"out");
        assert_eq!(output.stderr, b"err");
        assert!(!output.timed_out);
    }

    #[test]
    fn deadline_terminates_the_process() {
        let temp = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let program = executable(temp.path(), "slow", "#!/bin/sh\nexec /bin/sleep 30\n");
        let started = Instant::now();
        let output = run_bounded(&program, &[], temp.path(), Duration::from_millis(100), 1024)
            .unwrap_or_else(|error| panic!("{error}"));
        assert!(output.timed_out);
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn output_overflow_is_reported_not_truncated_silently() {
        let temp = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let program = executable(temp.path(), "chatty", "#!/bin/sh\nprintf '0123456789'\n");
        let output = run_bounded(&program, &[], temp.path(), Duration::from_secs(5), 4)
            .unwrap_or_else(|error| panic!("{error}"));
        assert!(output.overflow);
    }
}
