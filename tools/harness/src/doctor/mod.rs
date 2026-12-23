//! Repository and harness consistency diagnostics.

mod docs;
mod evidence;

pub use docs::markdown_links;

use std::collections::BTreeSet;
use std::fs;

use crate::error::Result;
use crate::graph;
use crate::model::{RequirementStatus, TaskStatus};
use crate::store::{Harness, now_rfc3339, parse_timestamp, sha256_hex};

/// Diagnostic severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Error => "ERROR",
            Self::Warning => "WARN",
            Self::Info => "INFO",
        }
    }
}

/// One diagnostic line.
#[derive(Debug, Clone)]
pub struct Diagnostic {
    pub severity: Severity,
    pub area: String,
    pub message: String,
}

/// Aggregated diagnostics.
#[derive(Debug, Default)]
pub struct DoctorReport {
    pub diagnostics: Vec<Diagnostic>,
}

impl DoctorReport {
    fn push(&mut self, severity: Severity, area: &str, message: impl Into<String>) {
        self.diagnostics.push(Diagnostic {
            severity,
            area: area.to_owned(),
            message: message.into(),
        });
    }

    pub fn errors(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == Severity::Error)
            .count()
    }

    pub fn warnings(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == Severity::Warning)
            .count()
    }

    pub fn is_ok(&self) -> bool {
        self.errors() == 0
    }
}

/// Run every diagnostic that can be evaluated without executing gates.
pub fn run(h: &Harness) -> Result<DoctorReport> {
    let mut report = DoctorReport::default();
    let requirements = match h.requirements() {
        Ok(requirements) => {
            for issue in graph::validate_requirements(&requirements) {
                let severity = match issue.severity {
                    graph::IssueSeverity::Error => Severity::Error,
                    graph::IssueSeverity::Warning => Severity::Warning,
                };
                report.push(severity, "requirements", issue.message);
            }
            Some(requirements)
        }
        Err(error) => {
            report.push(Severity::Error, "requirements", error.to_string());
            None
        }
    };

    let gates = match h.gates() {
        Ok(gates) => {
            let mut seen = BTreeSet::new();
            for gate in &gates.gates {
                if !seen.insert(gate.id.clone()) {
                    report.push(
                        Severity::Error,
                        "gates",
                        format!("duplicate gate id {}", gate.id),
                    );
                }
                if gate.command.is_empty() {
                    report.push(
                        Severity::Error,
                        "gates",
                        format!("gate {} has an empty command", gate.id),
                    );
                }
            }
            Some(gates)
        }
        Err(error) => {
            report.push(Severity::Error, "gates", error.to_string());
            None
        }
    };

    let snapshot = match h.snapshot_full() {
        Ok(snapshot) => Some(snapshot),
        Err(error) => {
            report.push(Severity::Error, "state", error.to_string());
            None
        }
    };

    let skills = match h.skills() {
        Ok(skills) => Some(skills),
        Err(error) => {
            report.push(Severity::Error, "skills", error.to_string());
            None
        }
    };

    if let Some(requirements) = &requirements
        && let Some(gates) = &gates
    {
        for requirement in &requirements.requirements {
            for gate_id in &requirement.gates {
                if gates.by_id(gate_id).is_none() {
                    report.push(
                        Severity::Error,
                        "requirements",
                        format!("{} requires unknown gate {gate_id}", requirement.id),
                    );
                }
            }
            for path in &requirement.implementation {
                if !h.root.join(path).exists() {
                    report.push(
                        Severity::Warning,
                        "requirements",
                        format!("{} declares missing path {path}", requirement.id),
                    );
                }
            }
            for doc in &requirement.docs {
                if !h.root.join(doc).exists() {
                    report.push(
                        Severity::Warning,
                        "requirements",
                        format!("{} declares missing documentation {doc}", requirement.id),
                    );
                }
            }
        }
    }

    if let (Some(requirements), Some(snapshot)) = (&requirements, &snapshot) {
        for issue in graph::validate_tasks(&snapshot.tasks, requirements) {
            let severity = match issue.severity {
                graph::IssueSeverity::Error => Severity::Error,
                graph::IssueSeverity::Warning => Severity::Warning,
            };
            report.push(severity, "tasks", issue.message);
        }

        let raw = fs::read(h.harness_dir().join("requirements.toml"))?;
        let hash = sha256_hex(&raw);
        if !snapshot.state.registry_hash.is_empty() && snapshot.state.registry_hash != hash {
            report.push(
                Severity::Warning,
                "registry",
                "requirements changed since the last sync; run `just harness-sync`",
            );
        }
        let current_ids: BTreeSet<&String> = requirements
            .requirements
            .iter()
            .map(|requirement| &requirement.id)
            .collect();
        for id in &snapshot.state.registry_ids {
            if !current_ids.contains(id) {
                report.push(
                    Severity::Error,
                    "registry",
                    format!("requirement {id} disappeared from the registry"),
                );
            }
        }

        if let Some(active) = &snapshot.state.active_task {
            match snapshot.tasks.by_id(active) {
                None => report.push(
                    Severity::Error,
                    "state",
                    format!("active task {active} does not exist"),
                ),
                Some(task) if task.status != TaskStatus::InProgress => report.push(
                    Severity::Warning,
                    "state",
                    format!(
                        "active task {active} is {} instead of IN_PROGRESS",
                        task.status.as_str()
                    ),
                ),
                Some(_) => {}
            }
        }

        for task in &snapshot.tasks.tasks {
            if task.status == TaskStatus::Verified
                && let Some(requirement) = requirements.by_id(&task.requirement)
                && requirement.status == RequirementStatus::Retired
            {
                report.push(
                    Severity::Warning,
                    "tasks",
                    format!(
                        "{} is verified for retired requirement {}",
                        task.id, requirement.id
                    ),
                );
            }
        }

        evidence::check(h, requirements, snapshot, &mut report)?;
    }

    if let Some(skills) = &skills {
        let known: BTreeSet<&String> = skills.skills.iter().map(|skill| &skill.name).collect();
        for entry in &skills.skills {
            if let Some(path) = entry.source.split_once(':').map(|(_, path)| path)
                && !h.root.join(path).exists()
            {
                report.push(
                    Severity::Error,
                    "skills",
                    format!("{} source is missing: {path}", entry.name),
                );
            }
        }
        for route in &skills.routes {
            for skill in &route.skills {
                if !known.contains(skill) {
                    report.push(
                        Severity::Error,
                        "skills",
                        format!("route {} references unknown skill {skill}", route.tag),
                    );
                }
            }
        }
    }

    docs::check(h, &mut report);

    let lock_path = h.harness_dir().join(".lock");
    if lock_path.exists() {
        let stale = fs::metadata(&lock_path)
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age.as_secs() > h.config.execution.stale_lock_secs);
        report.push(
            if stale {
                Severity::Warning
            } else {
                Severity::Info
            },
            "state",
            if stale {
                "a stale harness lock exists; the next mutation will clear it"
            } else {
                "another harness operation currently holds the lock"
            },
        );
    }

    let handoff = h.harness_dir().join("handoff.md");
    if !handoff.is_file() {
        report.push(
            Severity::Warning,
            "session",
            "handoff.md is missing; run `just harness-handoff`",
        );
    } else if let Some(snapshot) = &snapshot {
        let handoff_time = fs::metadata(&handoff)
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| {
                modified
                    .duration_since(std::time::UNIX_EPOCH)
                    .ok()
                    .map(|duration| duration.as_secs())
            });
        let state_time = parse_timestamp(&snapshot.state.updated_at)
            .map(|timestamp| timestamp.as_second().max(0) as u64);
        if let (Some(handoff_time), Some(state_time)) = (handoff_time, state_time)
            && handoff_time + 60 < state_time
        {
            report.push(
                Severity::Warning,
                "session",
                format!(
                    "handoff.md is older than state.json (checked {}); regenerate it",
                    now_rfc3339()
                ),
            );
        }
    }

    Ok(report)
}
#[cfg(test)]
#[path = "../doctor_tests.rs"]
mod tests;
