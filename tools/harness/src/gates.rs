//! Quality gate execution with timeouts, skip detection, and redaction.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::error::{HarnessError, Result};
use crate::model::{EvidenceStatus, EvidenceSummary, Gate};
use crate::store::Harness;

/// Result of executing one gate.
#[derive(Debug, Clone)]
pub struct GateOutcome {
    pub gate: String,
    pub exit_code: Option<i32>,
    pub status: EvidenceStatus,
    pub output: String,
    pub duration_ms: u64,
    pub summary: EvidenceSummary,
    pub note: Option<String>,
}

/// Execute one gate in the repository root with a bounded timeout.
pub fn run(h: &Harness, gate: &Gate) -> Result<GateOutcome> {
    if gate.command.is_empty() {
        return Err(HarnessError::Config(format!(
            "gate {} has an empty command",
            gate.id
        )));
    }
    let timeout = Duration::from_secs(
        gate.timeout_secs
            .unwrap_or(h.config.execution.default_timeout_secs),
    );
    let started = Instant::now();
    let mut command = Command::new(&gate.command[0]);
    command
        .args(&gate.command[1..])
        .current_dir(&h.root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            let output = format!("gate could not start: {error}");
            return Ok(GateOutcome {
                gate: gate.id.clone(),
                exit_code: None,
                status: EvidenceStatus::Blocked,
                output,
                duration_ms: started.elapsed().as_millis() as u64,
                summary: EvidenceSummary::default(),
                note: Some("gate command could not be started".to_owned()),
            });
        }
    };

    let stdout_handle = child.stdout.take().map(|mut stream| {
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = stream.read_to_string(&mut text);
            text
        })
    });
    let stderr_handle = child.stderr.take().map(|mut stream| {
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = stream.read_to_string(&mut text);
            text
        })
    });

    let mut timed_out = false;
    let exit_status = loop {
        match child.try_wait()? {
            Some(status) => break status,
            None => {
                if started.elapsed() >= timeout {
                    let _ = child.kill();
                    timed_out = true;
                    break child.wait()?;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    };

    let stdout = stdout_handle
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    let stderr = stderr_handle
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    let output = redact(&format!("{stdout}{stderr}"));
    let exit_code = exit_status.code();
    let duration_ms = started.elapsed().as_millis() as u64;
    let summary = summary_from_output(&output);

    let mut status = if exit_status.success() {
        EvidenceStatus::Pass
    } else {
        EvidenceStatus::Fail
    };
    let mut note = None;
    if timed_out {
        status = EvidenceStatus::Fail;
        note = Some(format!(
            "gate timed out after {} seconds",
            timeout.as_secs()
        ));
    }
    if gate.forbid_skips
        && let Some(line) = nonzero_skip(&output)
    {
        status = EvidenceStatus::Fail;
        note = Some(format!(
            "skipped or ignored tests are not passing tests: {line}"
        ));
    }

    Ok(GateOutcome {
        gate: gate.id.clone(),
        exit_code,
        status,
        output,
        duration_ms,
        summary,
        note,
    })
}

/// Find a line reporting a nonzero skipped or ignored test count.
pub fn nonzero_skip(output: &str) -> Option<String> {
    for line in output.lines() {
        for keyword in ["skipped", "ignored"] {
            if keyword_count(line, keyword).is_some_and(|count| count > 0) {
                return Some(line.trim().to_owned());
            }
        }
    }
    None
}

/// Count following a standalone keyword occurrence.
///
/// The keyword must not be part of an identifier (for example the test name
/// `skipped_tests_are_detected`) and must be preceded by a number.
fn keyword_count(line: &str, keyword: &str) -> Option<u64> {
    let lower = line.to_ascii_lowercase();
    let mut start = 0;
    while let Some(relative) = lower[start..].find(keyword) {
        let position = start + relative;
        let after = lower[position + keyword.len()..].chars().next();
        let part_of_identifier =
            after.is_some_and(|character| character.is_ascii_alphanumeric() || character == '_');
        if !part_of_identifier && let Some(count) = number_before(&lower[..position]) {
            return Some(count);
        }
        start = position + keyword.len();
    }
    None
}

/// Last integer appearing before `position`.
fn number_before(text: &str) -> Option<u64> {
    text.split(|character: char| !character.is_ascii_digit())
        .rfind(|token| !token.is_empty())
        .and_then(|token| token.parse().ok())
}

/// Extract test counts from common test runner summaries.
pub fn summary_from_output(output: &str) -> EvidenceSummary {
    let mut summary = EvidenceSummary::default();
    for line in output.lines() {
        let lower = line.to_ascii_lowercase();
        if summary.tests_run.is_none() && lower.contains("tests run") {
            summary.tests_run = keyword_count(line, "tests run");
        }
        if summary.tests_passed.is_none() {
            summary.tests_passed = keyword_count(line, "passed");
        }
        if summary.skipped.is_none() {
            summary.skipped = keyword_count(line, "skipped");
        }
    }
    summary
}

/// Mask values that follow a sensitive key.
pub fn redact(text: &str) -> String {
    text.lines().map(redact_line).collect::<Vec<_>>().join("\n")
}

const SENSITIVE_MARKERS: [&str; 9] = [
    "token",
    "secret",
    "password",
    "api_key",
    "apikey",
    "authorization",
    "bearer",
    "private_key",
    "credential",
];

fn redact_line(line: &str) -> String {
    let lower = line.to_ascii_lowercase();
    if !SENSITIVE_MARKERS
        .iter()
        .any(|marker| lower.contains(marker))
    {
        return line.to_owned();
    }
    for separator in ['=', ':'] {
        if let Some(index) = line.rfind(separator) {
            let value = line[index + 1..].trim();
            if value.len() >= 8 {
                return format!("{} <redacted>", &line[..=index]);
            }
        }
    }
    line.to_owned()
}

/// Tool versions captured with evidence.
pub fn tool_versions(root: &Path) -> BTreeMap<String, String> {
    let mut versions = BTreeMap::new();
    for tool in ["cargo", "rustc", "python3", "just"] {
        if let Ok(output) = Command::new(tool)
            .arg("--version")
            .current_dir(root)
            .output()
            && output.status.success()
        {
            let version = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            if !version.is_empty() {
                versions.insert(tool.to_owned(), version);
            }
        }
    }
    versions
}

/// Keep the last `lines` lines of captured output.
pub fn tail(text: &str, lines: usize) -> String {
    let collected: Vec<&str> = text.lines().collect();
    let start = collected.len().saturating_sub(lines);
    collected[start..].join("\n")
}
