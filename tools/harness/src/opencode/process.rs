use std::{
    fs, io,
    path::PathBuf,
    process::{Child, ExitStatus},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::subprocess::{join_reader, terminate};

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
        let stdout = join_reader(self.stdout_reader.take()).map_err(OpenCodeError::Reader)?;
        let stderr = join_reader(self.stderr_reader.take()).map_err(OpenCodeError::Reader)?;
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
