//! Line-delimited JSON-RPC over stdio for external (cross-language) plugins.
//!
//! A [`StdioPlugin`] spawns one external process, sends newline-terminated
//! JSON-RPC 2.0 requests on its stdin, and reads one response line per
//! request from its stdout on a reader thread with a bounded wait. The
//! plugin's stderr is discarded (`Stdio::null`) so a chatty plugin cannot
//! deadlock on a full pipe. Dropping the plugin (or any timeout/error
//! path) closes stdin and kills+reaps the child: no orphan processes.
//!
//! This is the transport used by the capability-negotiation contract in
//! [`crate::contracts`]; the same request/response lines can be carried by
//! other transports later without changing contract semantics.

use std::io::{BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::contracts::{Capability, CapabilityManifest, NEGOTIATE_METHOD};
use crate::plugin_policy::{PluginPolicy, PolicyDenial};
use crate::sandbox::{SandboxError, SandboxPolicy};

mod line_reader;
mod plugin_slots;

/// Failure of a stdio plugin interaction. Messages never contain request
/// payloads, credentials, or plugin output beyond a JSON-RPC error code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginError {
    /// The plugin process could not be spawned.
    Spawn,
    /// The admission policy denied the spawn; no process was started.
    PolicyDenied(PolicyDenial),
    /// The requested sandbox could not be applied; no process was started.
    Sandbox(SandboxError),
    /// Writing to or reading from the plugin failed.
    Io,
    /// No response arrived within the configured timeout; the plugin was killed.
    Timeout,
    /// The plugin closed its stdout (exited or crashed).
    Closed,
    /// The plugin emitted a response line larger than the configured protocol limit.
    OutputTooLarge,
    /// The process-wide active plugin limit has been reached.
    ConcurrencyLimit,
    /// The plugin replied with a line that is not a matching JSON-RPC response.
    MalformedResponse,
    /// The plugin rejected the request with this JSON-RPC error code.
    Rejected { code: i64 },
}

impl std::fmt::Display for PluginError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Spawn => write!(formatter, "plugin process could not be spawned"),
            Self::PolicyDenied(denial) => write!(formatter, "plugin spawn denied: {denial}"),
            Self::Sandbox(error) => write!(formatter, "plugin sandbox unavailable: {error}"),
            Self::Io => write!(formatter, "plugin stdio operation failed"),
            Self::Timeout => write!(formatter, "plugin did not respond within the timeout"),
            Self::Closed => write!(formatter, "plugin closed its output stream"),
            Self::OutputTooLarge => write!(formatter, "plugin response exceeded the line limit"),
            Self::ConcurrencyLimit => write!(formatter, "active plugin process limit reached"),
            Self::MalformedResponse => {
                write!(formatter, "plugin returned a malformed response")
            }
            Self::Rejected { code } => {
                write!(formatter, "plugin rejected the request (code {code})")
            }
        }
    }
}

impl std::error::Error for PluginError {}

/// A spawned external plugin speaking line-delimited JSON-RPC over stdio.
pub struct StdioPlugin {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<Result<String, PluginError>>,
    timeout: Duration,
    _permit: plugin_slots::PluginPermit<'static>,
    /// Files owned by the spawn (e.g. sandbox-exec profile), removed on
    /// reap — never before, since the wrapper may still need to read them.
    cleanup_files: Vec<std::path::PathBuf>,
}

impl StdioPlugin {
    /// Spawn under an admission policy: allowlist + required-capability
    /// checks run *before* the process starts (fail closed). Prefer this
    /// over [`Self::spawn`] whenever the program/manifest are not already
    /// trusted by the caller.
    pub fn spawn_with_policy(
        policy: &PluginPolicy,
        program: &Path,
        args: &[&str],
        workdir: Option<&Path>,
        timeout: Duration,
        manifest: &CapabilityManifest,
    ) -> Result<Self, PluginError> {
        policy
            .check(program, manifest)
            .map_err(PluginError::PolicyDenied)?;
        Self::spawn(program, args, workdir, timeout)
    }

    /// Spawn under a sandbox policy. If the sandbox cannot be applied,
    /// the spawn fails closed: no process is started.
    pub fn spawn_sandboxed(
        policy: &SandboxPolicy,
        program: &Path,
        args: &[&str],
        workdir: Option<&Path>,
        timeout: Duration,
    ) -> Result<Self, PluginError> {
        let read_paths =
            crate::sandbox::effective_read_paths(&policy.read_paths, program, args, workdir);
        let write_paths = crate::sandbox::effective_write_paths(&policy.write_paths);
        let canonical = SandboxPolicy {
            read_paths: crate::sandbox::canonicalize_paths(&read_paths)
                .map_err(PluginError::Sandbox)?,
            write_paths: crate::sandbox::canonicalize_paths(&write_paths)
                .map_err(PluginError::Sandbox)?,
            network: policy.network,
        };
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if let Some(workdir) = workdir {
            command.current_dir(workdir);
        }
        #[cfg(target_os = "macos")]
        {
            let profile = crate::sandbox::macos_profile(&canonical, &canonical.write_paths)
                .map_err(PluginError::Sandbox)?;
            static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let profile_path =
                std::env::temp_dir().join(format!("axvora-sandbox-{}-{n}.sb", std::process::id()));
            std::fs::write(&profile_path, profile).map_err(|_| PluginError::Io)?;
            let mut wrapped = Command::new("/usr/bin/sandbox-exec");
            wrapped
                .arg("-f")
                .arg(&profile_path)
                .arg(program)
                .args(args)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            if let Some(workdir) = workdir {
                wrapped.current_dir(workdir);
            }
            Self::spawn_from_command(wrapped, timeout, vec![profile_path])
        }
        #[cfg(all(target_os = "linux", feature = "sandbox-landlock"))]
        {
            // No unsafe pre_exec (workspace forbids unsafe): spawn the
            // sibling helper binary, which applies Landlock to itself
            // and then execs the real program. Helper missing or policy
            // application failure => fail closed, nothing runs.
            let runner = std::env::current_exe()
                .ok()
                .and_then(|exe| {
                    // Bins land in target/debug/; test binaries live deeper
                    // (deps/, or build/<pkg>/<hash>/out/). Walk ancestors.
                    let mut dir = exe.parent();
                    for _ in 0..6 {
                        let candidate = dir?.join("axvora-sandbox-runner");
                        if candidate.is_file() {
                            return Some(candidate);
                        }
                        dir = dir.and_then(|d| d.parent());
                    }
                    None
                })
                .ok_or(PluginError::Sandbox(SandboxError::Unsupported))?;
            let mut wrapped = Command::new(runner);
            for path in &canonical.read_paths {
                wrapped.arg(format!("--read={}", path.display()));
            }
            for path in &canonical.write_paths {
                wrapped.arg(format!("--write={}", path.display()));
            }
            if canonical.network {
                wrapped.arg("--network");
            }
            wrapped
                .arg("--")
                .arg(program)
                .args(args)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            if let Some(workdir) = workdir {
                wrapped.current_dir(workdir);
            }
            Self::spawn_from_command(wrapped, timeout, Vec::new())
        }
        #[cfg(not(any(
            target_os = "macos",
            all(target_os = "linux", feature = "sandbox-landlock")
        )))]
        {
            let _ = (&canonical, timeout);
            Err(PluginError::Sandbox(SandboxError::Unsupported))
        }
    }

    /// Spawn `program` with `args`, communicating over piped stdin/stdout.
    pub fn spawn(
        program: &Path,
        args: &[&str],
        workdir: Option<&Path>,
        timeout: Duration,
    ) -> Result<Self, PluginError> {
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if let Some(workdir) = workdir {
            command.current_dir(workdir);
        }
        Self::spawn_from_command(command, timeout, Vec::new())
    }

    fn spawn_from_command(
        mut command: Command,
        timeout: Duration,
        cleanup_files: Vec<std::path::PathBuf>,
    ) -> Result<Self, PluginError> {
        let permit = plugin_slots::PROCESS_SLOTS
            .acquire()
            .ok_or(PluginError::ConcurrencyLimit)?;
        let mut child = command.spawn().map_err(|_| PluginError::Spawn)?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().ok_or(PluginError::Spawn)?;
        let (sender, lines) =
            sync_channel::<Result<String, PluginError>>(line_reader::MAX_QUEUED_PLUGIN_LINES);
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                match line_reader::read_line(&mut reader, line_reader::MAX_PLUGIN_LINE_BYTES) {
                    Ok(Some(line)) => {
                        if sender.send(Ok(line)).is_err() {
                            break;
                        }
                    }
                    Ok(None) => break,
                    Err(line_reader::LineReadError::TooLarge) => {
                        let _ = sender.send(Err(PluginError::OutputTooLarge));
                        break;
                    }
                    Err(line_reader::LineReadError::InvalidUtf8) => {
                        let _ = sender.send(Err(PluginError::MalformedResponse));
                        break;
                    }
                    Err(line_reader::LineReadError::Io) => {
                        let _ = sender.send(Err(PluginError::Io));
                        break;
                    }
                }
            }
        });
        Ok(Self {
            child,
            stdin,
            lines,
            timeout,
            _permit: permit,
            cleanup_files,
        })
    }

    /// Write one raw JSON-RPC line without reading a response
    /// (notifications).
    pub fn notify(&mut self, line: &str) -> Result<(), PluginError> {
        let stdin = self.stdin.as_mut().ok_or(PluginError::Closed)?;
        stdin
            .write_all(line.as_bytes())
            .and_then(|()| stdin.write_all(b"\n"))
            .and_then(|()| stdin.flush())
            .map_err(|_| PluginError::Io)
    }

    /// Read the next raw line from the plugin (e.g. notifications or a
    /// response after `notify`), with the configured timeout.
    pub fn next_line(&mut self) -> Result<String, PluginError> {
        self.receive_line()
    }

    /// Send one raw JSON-RPC request line and return the raw response line.
    pub fn request(&mut self, request_line: &str) -> Result<String, PluginError> {
        let stdin = self.stdin.as_mut().ok_or(PluginError::Closed)?;
        stdin
            .write_all(request_line.as_bytes())
            .and_then(|()| stdin.write_all(b"\n"))
            .and_then(|()| stdin.flush())
            .map_err(|_| PluginError::Io)?;
        self.receive_line()
    }

    fn receive_line(&mut self) -> Result<String, PluginError> {
        let result = match self.lines.recv_timeout(self.timeout) {
            Ok(result) => result,
            Err(RecvTimeoutError::Timeout) => Err(PluginError::Timeout),
            Err(RecvTimeoutError::Disconnected) => Err(PluginError::Closed),
        };
        if result.is_err() {
            self.kill_and_reap();
        }
        result
    }

    /// Negotiate capabilities with the plugin via `axvora.negotiate`.
    ///
    /// Returns the negotiated capabilities on success. A plugin-side
    /// rejection (unsupported version, missing capability, …) is
    /// [`PluginError::Rejected`] and leaves the plugin usable for the
    /// next request; transport failures kill the plugin.
    pub fn negotiate(
        &mut self,
        id: u64,
        manifest: &CapabilityManifest,
        required: &[Capability],
    ) -> Result<Vec<Capability>, PluginError> {
        let request = serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": NEGOTIATE_METHOD,
            "params": {
                "manifest": manifest,
                "required": required,
            }
        });
        let response_line = self.request(&request.to_string())?;
        let response: Value =
            serde_json::from_str(&response_line).map_err(|_| PluginError::MalformedResponse)?;
        if response.get("id").and_then(Value::as_u64) != Some(id) {
            return Err(PluginError::MalformedResponse);
        }
        if let Some(error) = response.get("error") {
            let code = error.get("code").and_then(Value::as_i64).unwrap_or(-1);
            return Err(PluginError::Rejected { code });
        }
        let negotiated: Vec<Capability> = response
            .get("result")
            .and_then(|result| result.get("negotiated"))
            .and_then(|value| serde_json::from_value(value.clone()).ok())
            .ok_or(PluginError::MalformedResponse)?;
        Ok(negotiated)
    }

    /// Close stdin and wait up to the timeout for exit, then kill.
    pub fn shutdown(mut self) {
        self.stdin.take();
        let deadline = Instant::now() + self.timeout;
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => return,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                _ => {
                    self.kill_and_reap();
                    return;
                }
            }
        }
    }

    fn kill_and_reap(&mut self) {
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
        for path in self.cleanup_files.drain(..) {
            let _ = std::fs::remove_file(path);
        }
    }
}

impl Drop for StdioPlugin {
    fn drop(&mut self) {
        self.kill_and_reap();
    }
}
