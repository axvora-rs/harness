//! Task lifecycle commands: status, sync, selection, gates, verification,
//! and review.
//!
//! Each function is one CLI use case; `dispatch` only routes to them.

use crate::error::{HarnessError, Result};
use crate::model::GateTier;
use crate::store::Harness;

use super::print_json;

pub(super) fn status(h: &Harness, json: bool) -> Result<()> {
    let (report, goals) = crate::audit::status_with_goals(h)?;
    if json {
        print_json(&serde_json::json!({
            "session": report.session,
            "active_task": report.active_task,
            "next_ready": report.next_ready,
            "tasks": report.task_counts,
            "open_blockers": report.open_blockers,
            "coverage_percent": report.coverage_percent,
            "verified_requirements": report.verified,
            "active_requirements": report.active,
            "completed_this_session": report.completed_this_session,
            "goals": goals.goal_counts,
            "open_goal_blockers": goals.open_goal_blockers,
        }))
    } else {
        println!("AXVORA harness status");
        println!(
            "  session: {}",
            report.session.as_deref().unwrap_or("(none)")
        );
        println!(
            "  active task: {}",
            report.active_task.as_deref().unwrap_or("(none)")
        );
        println!(
            "  next ready: {}",
            report.next_ready.as_deref().unwrap_or("(none)")
        );
        println!(
            "  requirements: {}/{} verified ({}%)",
            report.verified, report.active, report.coverage_percent
        );
        println!("  open blockers: {}", report.open_blockers);
        println!("  open goal blockers: {}", goals.open_goal_blockers);
        println!(
            "  completed this session: {}",
            report.completed_this_session
        );
        for (status, count) in report.task_counts {
            println!("  tasks {status}: {count}");
        }
        for (status, count) in goals.goal_counts {
            println!("  goals {status}: {count}");
        }
        Ok(())
    }
}

pub(super) fn sync(h: &Harness) -> Result<()> {
    let report = crate::tasks::sync(h)?;
    println!("registry synchronized");
    println!("  added: {}", report.added.len());
    println!("  changed: {}", report.changed.len());
    println!("  invalidated: {}", report.invalidated.len());
    println!("  promoted: {}", report.promoted.len());
    println!("  parked: {}", report.blocked.len());
    Ok(())
}

pub(super) fn next(h: &Harness, task: Option<String>) -> Result<()> {
    let outcome = crate::tasks::start(h, task.as_deref())?;
    println!(
        "task {} is {} ({})",
        outcome.task,
        outcome.status.as_str(),
        if outcome.resumed {
            "resumed"
        } else {
            "acquired"
        }
    );
    Ok(())
}

pub(super) fn check(h: &Harness, tier: GateTier, task: Option<String>) -> Result<()> {
    let gates_file = h.gates()?;
    let selected: Vec<_> = gates_file.by_tier(tier).cloned().collect();
    if selected.is_empty() {
        return Err(HarnessError::Config(format!(
            "no gates configured for tier {tier:?}"
        )));
    }
    let target = match task {
        Some(id) => {
            let snapshot = h.snapshot_full()?;
            let task = snapshot
                .tasks
                .by_id(&id)
                .ok_or_else(|| HarnessError::Usage(format!("unknown task {id}")))?
                .clone();
            let requirements = h.requirements()?;
            let requirement = requirements
                .by_id(&task.requirement)
                .ok_or_else(|| {
                    HarnessError::Config(format!("unknown requirement {}", task.requirement))
                })?
                .clone();
            let gates_file = h.gates()?;
            let fingerprint = crate::evidence::fingerprint(h, &requirement, &gates_file)?;
            Some((task, requirement, fingerprint))
        }
        None => None,
    };
    let mut all_passed = true;
    for gate in &selected {
        let outcome = crate::gates::run(h, gate)?;
        println!(
            "{} {} ({} ms){}",
            gate.id,
            match outcome.status {
                crate::model::EvidenceStatus::Pass => "PASS",
                crate::model::EvidenceStatus::Fail => "FAIL",
                crate::model::EvidenceStatus::Blocked => "BLOCKED",
            },
            outcome.duration_ms,
            outcome
                .note
                .as_ref()
                .map(|note| format!(": {note}"))
                .unwrap_or_default()
        );
        if let Some((task, requirement, fingerprint)) = &target {
            let record = crate::evidence::record_from_outcome(
                h,
                requirement,
                task,
                gate,
                &outcome,
                fingerprint,
            )?;
            crate::evidence::save(h, &record)?;
        }
        if outcome.status != crate::model::EvidenceStatus::Pass {
            all_passed = false;
        }
    }
    if all_passed {
        Ok(())
    } else {
        Err(HarnessError::Gate(format!("{tier:?} tier failed")))
    }
}

pub(super) fn verify(
    h: &Harness,
    task: Option<String>,
    gates: Vec<String>,
    dry_run: bool,
) -> Result<()> {
    let report = crate::tasks::verify(h, task.as_deref(), &gates, dry_run)?;
    for gate in &report.gates {
        println!(
            "{} {:?} ({} ms){}",
            gate.gate,
            gate.status,
            gate.duration_ms,
            gate.evidence
                .as_ref()
                .map(|id| format!(" evidence {id}"))
                .unwrap_or_default()
        );
    }
    println!(
        "{}: implementation={} verification={:?} (level {})",
        report.task,
        report.status.as_str(),
        report.verification_status.as_str(),
        report
            .achieved_level
            .map(|level| level.as_str())
            .unwrap_or("none")
    );
    println!("{}", report.message);
    if report.dry_run || report.status == crate::model::TaskStatus::Verified {
        Ok(())
    } else if report.status == crate::model::TaskStatus::Failed {
        Err(HarnessError::Gate(report.message))
    } else {
        Ok(())
    }
}

pub(super) fn review(
    h: &Harness,
    task: Option<String>,
    pass: bool,
    fail: bool,
    reviewer: Option<String>,
    findings: Vec<String>,
) -> Result<()> {
    if pass && fail {
        return Err(HarnessError::Usage(
            "--pass and --fail are mutually exclusive".to_owned(),
        ));
    }
    if pass || fail {
        let status = crate::review::apply(
            h,
            task.as_deref(),
            pass,
            reviewer.as_deref().unwrap_or("self"),
            &findings,
        )?;
        println!("review recorded: task is {}", status.as_str());
        Ok(())
    } else {
        let report = crate::review::inspect(h, task.as_deref())?;
        for check in &report.checks {
            println!("{} {}: {}", check.status.as_str(), check.name, check.detail);
        }
        if report.passed() {
            Ok(())
        } else {
            Err(HarnessError::Gate("review checks failed".to_owned()))
        }
    }
}
