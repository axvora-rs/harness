//! Focused review checks before verification.

use std::fs;

use crate::error::{HarnessError, Result};
use crate::model::{Requirement, TaskStatus};
use crate::store::Harness;
use crate::tasks;

/// Outcome of one review check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckStatus {
    Pass,
    Warn,
    Fail,
}

impl CheckStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Warn => "WARN",
            Self::Fail => "FAIL",
        }
    }
}

/// One review finding.
#[derive(Debug, Clone)]
pub struct ReviewCheck {
    pub name: String,
    pub status: CheckStatus,
    pub detail: String,
}

/// Review report for a task.
#[derive(Debug)]
pub struct ReviewReport {
    pub task: String,
    pub checks: Vec<ReviewCheck>,
}

impl ReviewReport {
    pub fn passed(&self) -> bool {
        !self
            .checks
            .iter()
            .any(|check| check.status == CheckStatus::Fail)
    }

    pub fn failures(&self) -> Vec<String> {
        self.checks
            .iter()
            .filter(|check| check.status == CheckStatus::Fail)
            .map(|check| format!("{}: {}", check.name, check.detail))
            .collect()
    }
}

const PLACEHOLDER_MARKERS: [&str; 4] = [
    "todo!()",
    "unimplemented!()",
    "TODO: implement",
    "TODO(implement)",
];

/// Run mechanical review checks. This does not replace human or independent
/// agent review; it only blocks known placeholder patterns.
pub fn inspect(h: &Harness, task_id: Option<&str>) -> Result<ReviewReport> {
    let requirements = h.requirements()?;
    let snapshot = h.snapshot_full()?;
    let session = h.ensure_session(None)?;
    let id = tasks::resolve_active(&snapshot, task_id, &session)?;
    let task = snapshot
        .tasks
        .by_id(&id)
        .ok_or_else(|| HarnessError::Usage(format!("unknown task {id}")))?;
    let requirement = requirements
        .by_id(&task.requirement)
        .ok_or_else(|| HarnessError::Config(format!("unknown requirement {}", task.requirement)))?;

    let checks = vec![
        check_acceptance(requirement),
        check_paths(h, requirement),
        check_placeholders(h, requirement)?,
        check_tests(h, requirement),
        check_docs(h, requirement),
    ];

    Ok(ReviewReport { task: id, checks })
}

fn check_acceptance(requirement: &Requirement) -> ReviewCheck {
    if requirement.acceptance.is_empty() {
        ReviewCheck {
            name: "acceptance-criteria".to_owned(),
            status: CheckStatus::Fail,
            detail: "the requirement declares no acceptance criteria".to_owned(),
        }
    } else {
        ReviewCheck {
            name: "acceptance-criteria".to_owned(),
            status: CheckStatus::Pass,
            detail: format!("{} criteria declared", requirement.acceptance.len()),
        }
    }
}

fn check_paths(h: &Harness, requirement: &Requirement) -> ReviewCheck {
    let missing: Vec<&String> = requirement
        .implementation
        .iter()
        .filter(|path| !h.root.join(path.as_str()).exists())
        .collect();
    if missing.is_empty() {
        ReviewCheck {
            name: "implementation-paths".to_owned(),
            status: CheckStatus::Pass,
            detail: "all declared implementation paths exist".to_owned(),
        }
    } else {
        ReviewCheck {
            name: "implementation-paths".to_owned(),
            status: CheckStatus::Fail,
            detail: format!(
                "missing declared paths: {}",
                missing
                    .iter()
                    .map(|path| path.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }
}

fn check_placeholders(h: &Harness, requirement: &Requirement) -> Result<ReviewCheck> {
    let mut findings = Vec::new();
    for path in &requirement.implementation {
        let absolute = h.root.join(path);
        if absolute.is_file() {
            inspect_file(path, &absolute, &mut findings)?;
        } else if absolute.is_dir() {
            for entry in walk(&absolute)? {
                if entry.extension().and_then(|extension| extension.to_str()) == Some("rs") {
                    let relative = entry
                        .strip_prefix(&h.root)
                        .map(|path| path.to_string_lossy().replace('\\', "/"))
                        .unwrap_or_else(|_| entry.to_string_lossy().into_owned());
                    inspect_file(&relative, &entry, &mut findings)?;
                }
            }
        }
    }
    if findings.is_empty() {
        Ok(ReviewCheck {
            name: "placeholders".to_owned(),
            status: CheckStatus::Pass,
            detail: "no placeholder implementations found".to_owned(),
        })
    } else {
        Ok(ReviewCheck {
            name: "placeholders".to_owned(),
            status: CheckStatus::Fail,
            detail: findings.join("; "),
        })
    }
}

fn walk(directory: &std::path::Path) -> Result<Vec<std::path::PathBuf>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            if matches!(
                name.as_str(),
                "target" | ".git" | ".harness" | "vendor" | "third_party" | "node_modules"
            ) {
                // Vendored third-party sources are not AXVORA implementation;
                // upstream crates may contain unimplemented arms that are not
                // our placeholders.
                continue;
            }
            files.extend(walk(&path)?);
        } else {
            files.push(path);
        }
    }
    Ok(files)
}

fn inspect_file(
    relative: &str,
    absolute: &std::path::Path,
    findings: &mut Vec<String>,
) -> Result<()> {
    let content = fs::read_to_string(absolute).unwrap_or_default();
    if content.trim().is_empty() {
        findings.push(format!("{relative} is empty"));
        return Ok(());
    }
    for (number, line) in content.lines().enumerate() {
        let code = strip_string_literals(line).to_ascii_lowercase();
        for marker in PLACEHOLDER_MARKERS {
            if code.contains(&marker.to_ascii_lowercase()) {
                findings.push(format!("{relative}:{} contains `{marker}`", number + 1));
            }
        }
    }
    Ok(())
}

/// Remove double-quoted string contents so marker literals stored as data (for
/// example in this checker or in test fixtures) are not reported as code.
fn strip_string_literals(line: &str) -> String {
    let mut result = String::new();
    let mut in_string = false;
    let mut escaped = false;
    for character in line.chars() {
        if in_string {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                in_string = false;
                result.push('"');
            }
        } else if character == '"' {
            in_string = true;
            result.push('"');
        } else {
            result.push(character);
        }
    }
    result
}

fn check_tests(h: &Harness, requirement: &Requirement) -> ReviewCheck {
    let mut has_test = false;
    for path in &requirement.implementation {
        if path.contains("test") {
            has_test = true;
            break;
        }
        let absolute = h.root.join(path);
        if absolute.is_file()
            && let Ok(content) = fs::read_to_string(&absolute)
            && (content.contains("#[test]")
                || content.contains("#[tokio::test]")
                || content.contains("#[cfg(test)]"))
        {
            has_test = true;
            break;
        }
    }
    if has_test {
        ReviewCheck {
            name: "tests".to_owned(),
            status: CheckStatus::Pass,
            detail: "test code found in declared paths".to_owned(),
        }
    } else {
        ReviewCheck {
            name: "tests".to_owned(),
            status: CheckStatus::Warn,
            detail: "no test code found in declared implementation paths; confirm acceptance tests exist elsewhere".to_owned(),
        }
    }
}

fn check_docs(h: &Harness, requirement: &Requirement) -> ReviewCheck {
    let missing: Vec<&String> = requirement
        .docs
        .iter()
        .filter(|path| !h.root.join(path.as_str()).exists())
        .collect();
    if missing.is_empty() {
        ReviewCheck {
            name: "documentation".to_owned(),
            status: CheckStatus::Pass,
            detail: "all declared documentation paths exist".to_owned(),
        }
    } else {
        ReviewCheck {
            name: "documentation".to_owned(),
            status: CheckStatus::Warn,
            detail: format!(
                "missing documentation: {}",
                missing
                    .iter()
                    .map(|path| path.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }
}

/// Apply a review outcome to the task.
pub fn apply(
    h: &Harness,
    task_id: Option<&str>,
    pass: bool,
    reviewer: &str,
    findings: &[String],
) -> Result<TaskStatus> {
    let report = inspect(h, task_id)?;
    if pass && !report.passed() {
        return Err(HarnessError::Refused(format!(
            "review cannot pass with failing checks: {}",
            report.failures().join("; ")
        )));
    }
    let mut all_findings = findings.to_vec();
    for check in &report.checks {
        if check.status != CheckStatus::Pass {
            all_findings.push(format!(
                "[{}] {}: {}",
                check.status.as_str(),
                check.name,
                check.detail
            ));
        }
    }
    tasks::review_outcome(h, Some(&report.task), pass, reviewer, &all_findings)
}
