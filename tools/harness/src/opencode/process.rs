use std::{
    fs,
    io::{self, Read},
    path::PathBuf,
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use super::{OpenCodeError, OpenCodeEvent, OpenCodeUsage, parse_events};

/// Result from the CLI event stream and process exit status.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenCodeResult {
    pub exit_code: Option<i32>,
    pub success: bool,
    pub events: Vec<OpenCodeEvent>,
    pub session_id: Option<String>,
    pub text: String,
    /// Bounded, untrusted stderr from OpenCode. It can contain sensitive
    /// diagnostics; callers should review it before logging or displaying it.
    pub stderr: String,
    /// `None` means the CLI did not report usage metadata.
    pub usage: Option<OpenCodeUsage>,
}

/// Bounded, cancellable OpenCode child process.
pub struct OpenCodeProcess {
    pub(super) child: Child,
    pub(super) stdout_reader: Option<JoinHandle<io::Result<Vec<u8>>>>,
    pub(super) stderr_reader: Option<JoinHandle<io::Result<Vec<u8>>>>,
    pub(super) stdout_overflow: Arc<AtomicBool>,
    pub(super) stderr_overflow: Arc<AtomicBool>,
    pub(super) deadline: Instant,
    pub(super) max_output_bytes: usize,
    pub(super) completed: bool,
    pub(super) config_directory: Option<PathBuf>,
}

impl OpenCodeProcess {
    /// Poll the child and return parsed events once it exits.
    pub fn try_wait(&mut self) -> Result<Option<OpenCodeResult>, OpenCodeError> {
        if self.completed {
            return Err(OpenCodeError::AlreadyCompleted);
        }
        if self.stdout_overflow.load(Ordering::Relaxed)
            || self.stderr_overflow.load(Ordering::Relaxed)
        {
            let cleanup_succeeded = self.terminate();
            return Err(if cleanup_succeeded {
                OpenCodeError::OutputTooLarge {
                    limit: self.max_output_bytes,
                }
            } else {
                OpenCodeError::ProcessTreeCleanup
            });
        }

        let status = self.child.try_wait().map_err(OpenCodeError::Wait)?;
        if let Some(status) = status {
            if !self.readers_finished() {
                if Instant::now() >= self.deadline {
                    return Err(if self.terminate() {
                        OpenCodeError::TimedOut
                    } else {
                        OpenCodeError::ProcessTreeCleanup
                    });
                }
                return Ok(None);
            }
            return self.collect(status).map(Some);
        }

        if Instant::now() >= self.deadline {
            return Err(if self.terminate() {
                OpenCodeError::TimedOut
            } else {
                OpenCodeError::ProcessTreeCleanup
            });
        }
        Ok(None)
    }

    /// Wait until completion, timeout, or output overflow.
    ///
    /// This borrows the handle so callers can retry [`Self::cancel`] after a
    /// `ProcessTreeCleanup` error.
    pub fn wait(&mut self) -> Result<OpenCodeResult, OpenCodeError> {
        loop {
            if let Some(result) = self.try_wait()? {
                return Ok(result);
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// Stop the child and process group, then discard output. Returns an error if
    /// the host refuses process-group cleanup; the direct child is still reaped.
    pub fn cancel(&mut self) -> Result<(), OpenCodeError> {
        if self.completed {
            return Ok(());
        }
        if self.terminate() {
            Ok(())
        } else {
            Err(OpenCodeError::ProcessTreeCleanup)
        }
    }

    fn readers_finished(&self) -> bool {
        self.stdout_reader
            .as_ref()
            .is_some_and(JoinHandle::is_finished)
            && self
                .stderr_reader
                .as_ref()
                .is_some_and(JoinHandle::is_finished)
    }

    fn collect(&mut self, status: ExitStatus) -> Result<OpenCodeResult, OpenCodeError> {
        let stdout = join_reader(self.stdout_reader.take())?;
        let stderr = join_reader(self.stderr_reader.take())?;
        self.completed = true;
        self.remove_config_directory();
        if self.stdout_overflow.load(Ordering::Relaxed)
            || self.stderr_overflow.load(Ordering::Relaxed)
        {
            return Err(OpenCodeError::OutputTooLarge {
                limit: self.max_output_bytes,
            });
        }
        let events = parse_events(&stdout)?;
        let mut session_id = None;
        let mut text = String::new();
        let mut usage: Option<OpenCodeUsage> = None;
        for event in &events {
            if event.session_id.is_some() {
                session_id.clone_from(&event.session_id);
            }
            if let Some(event_text) = &event.text {
                text.push_str(event_text);
            }
            if let Some(event_usage) = &event.usage {
                let total = usage.get_or_insert_with(OpenCodeUsage::default);
                total.input_tokens = total
                    .input_tokens
                    .checked_add(event_usage.input_tokens)
                    .ok_or(OpenCodeError::InvalidJsonEvent)?;
                total.output_tokens = total
                    .output_tokens
                    .checked_add(event_usage.output_tokens)
                    .ok_or(OpenCodeError::InvalidJsonEvent)?;
                if let Some(cost) = event_usage.cost {
                    let total_cost = total.cost.unwrap_or_default() + cost;
                    if !total_cost.is_finite() {
                        return Err(OpenCodeError::InvalidJsonEvent);
                    }
                    total.cost = Some(total_cost);
                }
            }
        }
        Ok(OpenCodeResult {
            exit_code: status.code(),
            success: status.success(),
            events,
            session_id,
            text,
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
            usage,
        })
    }

    fn terminate(&mut self) -> bool {
        let cleanup_succeeded = terminate(&mut self.child);
        if cleanup_succeeded {
            self.detach_readers();
            self.completed = true;
            self.remove_config_directory();
        }
        cleanup_succeeded
    }

    fn remove_config_directory(&mut self) {
        if let Some(directory) = self.config_directory.take() {
            let _ = fs::remove_dir_all(directory);
        }
    }

    fn detach_readers(&mut self) {
        self.stdout_reader.take();
        self.stderr_reader.take();
    }
}

impl Drop for OpenCodeProcess {
    fn drop(&mut self) {
        if !self.completed {
            self.terminate();
        }
        self.remove_config_directory();
    }
}

pub(super) fn spawn_reader<R>(
    mut reader: R,
    limit: usize,
    overflow: Arc<AtomicBool>,
) -> io::Result<JoinHandle<io::Result<Vec<u8>>>>
where
    R: Read + Send + 'static,
{
    thread::Builder::new()
        .name("axvora-opencode-output".to_owned())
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

fn join_reader(reader: Option<JoinHandle<io::Result<Vec<u8>>>>) -> Result<Vec<u8>, OpenCodeError> {
    reader
        .ok_or(OpenCodeError::MissingPipe)?
        .join()
        .map_err(|_| OpenCodeError::ReaderPanicked)?
        .map_err(OpenCodeError::Reader)
}

pub(super) fn terminate(child: &mut Child) -> bool {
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

#[cfg(unix)]
pub(super) fn unix_process_group_empty(process_group_id: u32) -> Option<bool> {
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
