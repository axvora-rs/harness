//! Session and release commands: diagnostics, evaluation, audit, release
//! readiness, workspace gates, recovery, and handoff.
//!
//! Each function is one CLI use case; `dispatch` only routes to them.

use crate::error::{HarnessError, Result};
use crate::model::TaskStatus;
use crate::store::Harness;

use super::print_json;

pub(super) fn doctor(h: &Harness, json: bool) -> Result<()> {
    let report = crate::doctor::run(h)?;
    if json {
        let diagnostics: Vec<_> = report
            .diagnostics
            .iter()
            .map(|diagnostic| {
                serde_json::json!({
                    "severity": diagnostic.severity.as_str(),
                    "area": diagnostic.area,
                    "message": diagnostic.message,
                })
            })
            .collect();
        print_json(&serde_json::json!({
            "ok": report.is_ok(),
            "errors": report.errors(),
            "warnings": report.warnings(),
            "diagnostics": diagnostics,
        }))?;
    } else {
        for diagnostic in &report.diagnostics {
            println!(
                "{} [{}] {}",
                diagnostic.severity.as_str(),
                diagnostic.area,
                diagnostic.message
            );
        }
        println!(
            "doctor: {} error(s), {} warning(s)",
            report.errors(),
            report.warnings()
        );
    }
    if report.is_ok() {
        Ok(())
    } else {
        Err(HarnessError::State(format!(
            "doctor found {} error(s)",
            report.errors()
        )))
    }
}

pub(super) fn evaluate(h: &Harness) -> Result<()> {
    let report = crate::evaluate::run_all()?;
    for result in &report.results {
        println!(
            "{} {} {}: {}",
            if result.passed { "PASS" } else { "FAIL" },
            result.id,
            result.name,
            result.detail
        );
    }
    let directory = h.evaluations_dir();
    std::fs::create_dir_all(&directory)?;
    let path = directory.join(format!("{}.json", crate::store::compact_now()));
    std::fs::write(&path, serde_json::to_vec_pretty(&report)?)?;
    println!(
        "{} passed, {} failed; report: {}",
        report.passed(),
        report.failed(),
        path.display()
    );
    if report.failed() == 0 {
        Ok(())
    } else {
        Err(HarnessError::Gate(format!(
            "{} evaluation(s) failed",
            report.failed()
        )))
    }
}

pub(super) fn audit(h: &Harness, json: bool) -> Result<()> {
    let report = crate::audit::run(h)?;
    if json {
        let rows: Vec<_> = report
            .requirements
            .iter()
            .map(|row| {
                serde_json::json!({
                    "id": row.id,
                    "priority": row.priority.as_str(),
                    "lifecycle": format!("{:?}", row.lifecycle),
                    "task": row.task_status.map(|status| status.as_str()),
                    "required_level": row.required_level.as_str(),
                    "achieved_level": row.achieved_level.map(|level| level.as_str()),
                    "missing_gates": row.missing_gates,
                    "stale_records": row.stale_records,
                    "verified": row.verified(),
                })
            })
            .collect();
        print_json(&serde_json::json!({
            "active": report.active,
            "verified": report.verified,
            "coverage_percent": report.coverage_percent(),
            "open_blockers": report.open_blockers.len(),
            "requirements": rows,
        }))
    } else {
        println!(
            "requirements: {}/{} verified ({}%)",
            report.verified,
            report.active,
            report.coverage_percent()
        );
        for row in &report.requirements {
            println!(
                "  {} {:<10} {:<20} level {}/{} gates missing [{}]{}",
                row.id,
                row.priority.as_str(),
                row.task_status.map(TaskStatus::as_str).unwrap_or("no-task"),
                row.achieved_level
                    .map(|level| level.as_str())
                    .unwrap_or("none"),
                row.required_level.as_str(),
                row.missing_gates.join(", "),
                if row.stale_records > 0 {
                    format!(" ({} stale records)", row.stale_records)
                } else {
                    String::new()
                }
            );
        }
        if !report.open_blockers.is_empty() {
            println!("open blockers:");
            for blocker in &report.open_blockers {
                println!(
                    "  {} {}: {}",
                    blocker.id,
                    blocker.task.as_deref().unwrap_or("-"),
                    blocker.reason
                );
            }
        }
        Ok(())
    }
}

pub(super) fn release_check(h: &Harness, run_gates: bool) -> Result<()> {
    let report = crate::audit::release_check(h, run_gates)?;
    for issue in &report.issues {
        println!(
            "{} {}",
            if issue.blocking { "BLOCK" } else { "WARN " },
            issue.message
        );
    }
    for (gate, status) in &report.gates_run {
        println!("release gate {gate}: {status:?}");
    }
    if report.ready() {
        println!("release check: {}", report.verification_status().as_str());
        Ok(())
    } else {
        Err(HarnessError::Gate("release check failed".to_owned()))
    }
}

pub(super) fn workspace_check(h: &Harness) -> Result<()> {
    let gates = h.gates()?;
    let workspace_gates: Vec<_> = gates
        .gates
        .iter()
        .filter(|gate| gate.scope == crate::model::VerificationScope::Workspace)
        .collect();
    if workspace_gates.is_empty() {
        return Err(HarnessError::Config(
            "no workspace-scoped integration gates are configured".to_owned(),
        ));
    }
    let mut failed = false;
    for gate in workspace_gates {
        let outcome = crate::gates::run(h, gate)?;
        println!(
            "{} {:?} ({} ms)",
            gate.id, outcome.status, outcome.duration_ms
        );
        failed |= outcome.status != crate::model::EvidenceStatus::Pass;
    }
    if failed {
        Err(HarnessError::Gate(
            "shared workspace integration gates did not all pass".to_owned(),
        ))
    } else {
        Ok(())
    }
}

pub(super) fn resume(h: &Harness) -> Result<()> {
    let recovered = h.recover_expired_lease()?;
    let session = h.ensure_session(None)?;
    println!("session: {session}");
    if let Some(task) = recovered {
        println!("recovered interrupted task: {task}");
    }
    let handoff_path = h.harness_dir().join("handoff.md");
    let handoff = match std::fs::read_to_string(&handoff_path) {
        Ok(handoff) => handoff,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error.into()),
    };
    if handoff.trim().is_empty() {
        println!("no handoff recorded; run `just harness-next`");
    } else {
        println!("{handoff}");
    }
    Ok(())
}

pub(super) fn handoff(h: &Harness, notes: Vec<String>, print: bool) -> Result<()> {
    let path = h.write_handoff(&notes)?;
    println!("handoff written to {}", path.display());
    if print {
        println!("{}", std::fs::read_to_string(path)?);
    }
    if h.config_file.learning.enabled && h.config_file.learning.curate_on_handoff {
        let options = crate::learning::curator::CuratorOptions {
            dry_run: false,
            current_version: crate::learning::experience::detect_axvora_version(h.root()).ok(),
            now: None,
        };
        match crate::learning::curate(h, options) {
            Ok(report) if report.checked > 0 => {
                println!("learning curator: {}", report.summary());
            }
            Ok(_) => {}
            Err(error) => {
                eprintln!("warning: learning curator did not run: {error}");
            }
        }
    }
    Ok(())
}
