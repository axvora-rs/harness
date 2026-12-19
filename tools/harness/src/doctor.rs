//! Repository and harness consistency diagnostics.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use crate::error::Result;
use crate::evidence;
use crate::graph;
use crate::model::{EvidenceRecord, EvidenceStatus, RequirementStatus, TaskStatus};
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

    let snapshot = match h.snapshot() {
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

        // Freshness of verified tasks.
        let records = evidence::load_all(h)?;
        let mut digests: BTreeMap<String, String> = BTreeMap::new();
        for task in snapshot
            .tasks
            .tasks
            .iter()
            .filter(|task| task.status == TaskStatus::Verified)
        {
            let Some(requirement) = requirements.by_id(&task.requirement) else {
                continue;
            };
            let digest = match digests.get(&requirement.id) {
                Some(digest) => digest.clone(),
                None => {
                    let gates_file = h.gates()?;
                    let fingerprint = evidence::fingerprint(h, requirement, &gates_file)?;
                    digests.insert(requirement.id.clone(), fingerprint.digest.clone());
                    fingerprint.digest
                }
            };
            let fresh: Vec<_> = records
                .iter()
                .filter(|record| {
                    record.task == task.id
                        && record.fingerprint.digest == digest
                        && record.status == EvidenceStatus::Pass
                })
                .collect();
            let missing: Vec<&String> = requirement
                .gates
                .iter()
                .filter(|gate| !fresh.iter().any(|record| &&record.gate == gate))
                .collect();
            if !missing.is_empty() {
                report.push(
                    Severity::Error,
                    "evidence",
                    format!(
                        "{} is VERIFIED but lacks fresh passing evidence for: {}",
                        task.id,
                        missing
                            .iter()
                            .map(|gate| gate.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                );
            }
        }

        let stale_gate_count = stale_gates_without_replacement(&records, &digests).len();
        if stale_gate_count > 0 {
            report.push(
                Severity::Warning,
                "evidence",
                format!(
                    "{stale_gate_count} verified task gates have only stale evidence and must be re-run"
                ),
            );
        }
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

    check_doc_links(h.root(), &h.root.join("docs/index.md"), &mut report);
    let harness_docs = h.root.join("docs/harness");
    if harness_docs.is_dir()
        && let Ok(entries) = fs::read_dir(&harness_docs)
    {
        for entry in entries.flatten() {
            if entry
                .path()
                .extension()
                .and_then(|extension| extension.to_str())
                == Some("md")
            {
                check_doc_links(h.root(), &entry.path(), &mut report);
            }
        }
    }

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

fn stale_gates_without_replacement(
    records: &[EvidenceRecord],
    current_digests: &BTreeMap<String, String>,
) -> BTreeSet<(String, String)> {
    let fresh_gates: BTreeSet<(String, String)> = records
        .iter()
        .filter_map(|record| {
            let digest = current_digests.get(&record.requirement)?;
            (record.fingerprint.digest == *digest)
                .then(|| (record.task.clone(), record.gate.clone()))
        })
        .collect();

    records
        .iter()
        .filter_map(|record| {
            let digest = current_digests.get(&record.requirement)?;
            (record.fingerprint.digest != *digest)
                .then(|| (record.task.clone(), record.gate.clone()))
        })
        .filter(|gate| !fresh_gates.contains(gate))
        .collect()
}

fn check_doc_links(root: &Path, file: &Path, report: &mut DoctorReport) {
    let Ok(text) = fs::read_to_string(file) else {
        return;
    };
    let base = file.parent().unwrap_or(root);
    for target in markdown_links(&text) {
        if target.starts_with("http://")
            || target.starts_with("https://")
            || target.starts_with("mailto:")
            || target.starts_with('#')
        {
            continue;
        }
        let cleaned = target.split('#').next().unwrap_or(&target);
        if cleaned.is_empty() {
            continue;
        }
        let resolved = base.join(cleaned);
        if !resolved.exists() {
            let relative_file = file
                .strip_prefix(root)
                .map(|path| path.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|_| file.to_string_lossy().into_owned());
            report.push(
                Severity::Error,
                "docs",
                format!("{relative_file} links to missing {cleaned}"),
            );
        }
    }
}

/// Extract markdown link targets (not images).
pub fn markdown_links(text: &str) -> Vec<String> {
    let mut links = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("](") {
        rest = &rest[start + 2..];
        if let Some(end) = rest.find(')') {
            let target = rest[..end].trim();
            links.push(target.to_owned());
            rest = &rest[end + 1..];
        }
    }
    links
}

#[cfg(test)]
#[path = "doctor_tests.rs"]
mod tests;
