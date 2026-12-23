use std::time::{Duration, SystemTime};

use super::{
    EvidenceCommand, Harness, HarnessError, LessonCommand, Result, TaskCommand, print_json,
};
use crate::model::{Lesson, TaskStatus};

pub(super) fn task_command(h: &Harness, command: TaskCommand, json: bool) -> Result<()> {
    match command {
        TaskCommand::Start { task } => {
            let outcome = crate::tasks::start(h, task.as_deref())?;
            println!("{} {}", outcome.task, outcome.status.as_str());
            Ok(())
        }
        TaskCommand::Worktree { task } => {
            let path = crate::worktree::create(h, &task)?;
            println!("{task} worktree: {}", path.display());
            Ok(())
        }
        TaskCommand::Complete { task } => {
            let id = crate::tasks::complete(h, task.as_deref())?;
            println!("{id} IMPLEMENTED");
            Ok(())
        }
        TaskCommand::Show { task } => {
            let task = crate::tasks::show(h, &task)?;
            if json {
                print_json(&task)
            } else {
                println!(
                    "{} {} [implementation={} verification={}]",
                    task.id,
                    task.title,
                    task.status.as_str(),
                    task.verification_status.as_str()
                );
                println!("  requirement: {}", task.requirement);
                println!("  priority: {}", task.priority.as_str());
                println!("  attempts: {}/{}", task.attempts, task.max_attempts);
                if let Some(failure) = &task.last_failure {
                    println!("  last failure: {:?}: {}", failure.kind, failure.message);
                }
                for note in &task.notes {
                    println!("  note: {note}");
                }
                Ok(())
            }
        }
        TaskCommand::Fail {
            task,
            kind,
            message,
        } => {
            let id = crate::tasks::fail(h, task.as_deref(), kind.into(), &message)?;
            println!("{id} FAILED");
            Ok(())
        }
        TaskCommand::Block { task, kind, reason } => {
            let blocker = crate::tasks::block(h, task.as_deref(), kind.into(), &reason)?;
            println!("blocker {blocker} recorded");
            Ok(())
        }
        TaskCommand::Unblock { target } => {
            let cleared = crate::tasks::unblock(h, &target)?;
            println!("cleared: {}", cleared.join(", "));
            Ok(())
        }
        TaskCommand::Heartbeat { task } => {
            let epoch = crate::tasks::heartbeat(h, task.as_deref())?;
            if json {
                print_json(&serde_json::json!({"epoch": epoch}))
            } else {
                println!("lease renewed (epoch {epoch})");
                Ok(())
            }
        }
        TaskCommand::Retry { task, reset } => {
            let id = crate::tasks::retry(h, task.as_deref(), reset)?;
            println!("{id} returned to the ready queue");
            Ok(())
        }
    }
}

pub(super) fn evidence_command(h: &Harness, command: EvidenceCommand, json: bool) -> Result<()> {
    let records = crate::evidence::load_all(h)?;
    match command {
        EvidenceCommand::List { task } => {
            let selected: Vec<_> = records
                .iter()
                .filter(|record| task.as_ref().is_none_or(|task| &record.task == task))
                .collect();
            if json {
                print_json(&selected)
            } else if selected.is_empty() {
                println!("no evidence recorded");
                Ok(())
            } else {
                for record in selected {
                    println!("{} {}", record.id, crate::evidence::describe(record));
                }
                Ok(())
            }
        }
        EvidenceCommand::Show { id } => {
            let record = records
                .iter()
                .find(|record| record.id == id)
                .ok_or_else(|| HarnessError::Usage(format!("unknown evidence {id}")))?;
            if json {
                print_json(record)
            } else {
                println!("{}", crate::evidence::describe(record));
                println!("  command: {}", record.command.join(" "));
                println!("  exit code: {:?}", record.exit_code);
                println!("  fingerprint: {}", record.fingerprint.digest);
                if !record.output_tail.is_empty() {
                    println!("  output tail:\n{}", record.output_tail);
                }
                Ok(())
            }
        }
    }
}

pub(super) fn lesson_command(h: &Harness, command: LessonCommand, json: bool) -> Result<()> {
    match command {
        LessonCommand::Add {
            summary,
            root_cause,
            guardrail,
            task,
            requirement,
        } => {
            let lesson = h.update_lessons(|lessons| {
                let lesson = Lesson {
                    id: format!(
                        "L-{}-{}",
                        crate::store::compact_now(),
                        lessons.lessons.len() + 1
                    ),
                    created_at: crate::store::now_rfc3339(),
                    task,
                    requirement,
                    summary,
                    root_cause,
                    guardrail,
                    status: "recorded".to_owned(),
                };
                lessons.lessons.push(lesson.clone());
                Ok(lesson)
            })?;
            println!("lesson {} recorded", lesson.id);
            Ok(())
        }
        LessonCommand::List => {
            let lessons = h.lessons()?;
            if json {
                print_json(&lessons)
            } else if lessons.lessons.is_empty() {
                println!("no lessons recorded");
                Ok(())
            } else {
                for lesson in lessons.lessons {
                    println!("{} {}: {}", lesson.id, lesson.created_at, lesson.summary);
                    if !lesson.guardrail.is_empty() {
                        println!("  guardrail: {}", lesson.guardrail);
                    }
                }
                Ok(())
            }
        }
    }
}

pub(super) fn gc(h: &Harness, dry_run: bool) -> Result<()> {
    let mut removed = 0usize;
    let lock = h.harness_dir().join(".lock");
    if crate::store::lock_is_stale(
        &lock,
        Duration::from_secs(h.config.execution.stale_lock_secs),
    ) {
        if dry_run {
            println!("would remove stale lock");
        } else {
            std::fs::remove_file(&lock)?;
            println!("removed stale lock");
        }
        removed += 1;
    }

    for entry in std::fs::read_dir(h.harness_dir())? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') && name.contains(".tmp.") {
            if dry_run {
                println!("would remove temporary file {name}");
            } else {
                std::fs::remove_file(entry.path())?;
                println!("removed temporary file {name}");
            }
            removed += 1;
        }
    }

    let retention = Duration::from_secs(h.config.evidence.retention_days.saturating_mul(86_400));
    let cutoff = SystemTime::now().checked_sub(retention);
    let snapshot = h.snapshot_full()?;
    let verified: std::collections::BTreeSet<String> = snapshot
        .tasks
        .tasks
        .iter()
        .filter(|task| task.status == TaskStatus::Verified)
        .map(|task| task.id.clone())
        .collect();
    let records = crate::evidence::load_all(h)?;
    for record in records {
        if !verified.contains(&record.task) {
            continue;
        }
        let path = h
            .evidence_dir()
            .join(&record.task)
            .join(format!("{}.json", record.id));
        let modified = std::fs::metadata(&path)
            .and_then(|metadata| metadata.modified())
            .ok();
        let expired = match (modified, cutoff) {
            (Some(modified), Some(cutoff)) => modified < cutoff,
            _ => false,
        };
        if expired {
            if dry_run {
                println!("would remove expired evidence {}", record.id);
            } else {
                std::fs::remove_file(&path)?;
                println!("removed expired evidence {}", record.id);
            }
            removed += 1;
        }
    }

    println!(
        "{} {} item(s)",
        if dry_run { "would remove" } else { "removed" },
        removed
    );
    Ok(())
}
