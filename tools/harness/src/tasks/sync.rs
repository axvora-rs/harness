use crate::error::{HarnessError, Result};
use crate::evidence;
use crate::graph;
use crate::model::{EvidenceStatus, RequirementStatus, Task, TaskStatus, VerificationStatus};
use crate::store::{Harness, now_rfc3339, sha256_hex};

use super::{requirement_hash, task_id};

/// Summary of a registry synchronization.
#[derive(Default, Debug)]
pub struct SyncReport {
    pub added: Vec<String>,
    pub invalidated: Vec<String>,
    pub changed: Vec<String>,
    pub promoted: Vec<String>,
    pub blocked: Vec<String>,
}

/// Reconcile tasks with the requirements registry.
///
/// - New requirements get a task.
/// - Removed requirements are refused: ids must be restored or retired.
/// - Changed requirements invalidate verification of their task.
/// - Deferred or retired requirements are parked as blocked tasks.
pub fn sync(h: &Harness) -> Result<SyncReport> {
    let requirements = h.requirements()?;
    let raw = std::fs::read(h.harness_dir().join("requirements.toml"))?;
    let registry_hash = sha256_hex(&raw);
    let mut report = SyncReport::default();

    // Reopen verified tasks whose evidence no longer matches the current source.
    let records = evidence::load_all(h)?;
    let snapshot = h.snapshot_full()?;
    let mut stale_verified = Vec::new();
    for task in snapshot
        .tasks
        .tasks
        .iter()
        .filter(|task| task.status == TaskStatus::Verified)
    {
        let Some(requirement) = requirements.by_id(&task.requirement) else {
            continue;
        };
        let gates_file = h.gates()?;
        let fingerprint = evidence::fingerprint(h, requirement, &gates_file)?;
        let fresh = requirement.gates.iter().all(|gate| {
            records.iter().any(|record| {
                record.task == task.id
                    && &record.gate == gate
                    && record.status == EvidenceStatus::Pass
                    && record.fingerprint.digest == fingerprint.digest
            })
        });
        if !fresh {
            stale_verified.push(task.id.clone());
        }
    }

    h.mutate_full(|snapshot| {
        let current_ids: Vec<String> = requirements
            .requirements
            .iter()
            .map(|requirement| requirement.id.clone())
            .collect();
        let missing: Vec<&String> = snapshot
            .state
            .registry_ids
            .iter()
            .filter(|id| !current_ids.contains(id))
            .collect();
        if !missing.is_empty() {
            return Err(HarnessError::Refused(format!(
                "requirements disappeared from the registry: {}. Restore them or mark them retired.",
                missing
                    .iter()
                    .map(|id| id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }

        for requirement in &requirements.requirements {
            let id = task_id(&requirement.id);
            let hash = requirement_hash(requirement)?;
            let changed = snapshot
                .state
                .registry_entries
                .get(&requirement.id)
                .is_some_and(|previous| previous != &hash);
            let dependencies: Vec<String> = requirement
                .dependencies
                .iter()
                .map(|dependency| task_id(dependency))
                .collect();

            match snapshot.tasks.by_id_mut(&id) {
                None => {
                    let now = now_rfc3339();
                    let parked =
                        requirement.status != RequirementStatus::Active;
                    snapshot.tasks.tasks.push(Task {
                        id: id.clone(),
                        requirement: requirement.id.clone(),
                        title: requirement.title.clone(),
                        priority: requirement.priority,
                        status: if parked {
                            TaskStatus::Blocked
                        } else {
                            TaskStatus::Pending
                        },
                        verification_status: VerificationStatus::Unverified,
                        dependencies,
                        owner: None,
                        lease: None,
                        attempts: 0,
                        max_attempts: h.config.execution.max_attempts,
                        lease_counter: 0,
                        execution_uncertain: false,
                        last_failure: None,
                        notes: if parked {
                            vec![format!(
                                "requirement is {:?}; task parked",
                                requirement.status
                            )]
                        } else {
                            Vec::new()
                        },
                        created_at: now.clone(),
                        updated_at: now,
                    });
                    report.added.push(id);
                }
                Some(task) => {
                    task.title = requirement.title.clone();
                    task.priority = requirement.priority;
                    task.dependencies = dependencies;
                    if changed {
                        report.changed.push(requirement.id.clone());
                        if matches!(
                            task.status,
                            TaskStatus::Verified
                                | TaskStatus::Verifying
                                | TaskStatus::ReviewRequired
                                | TaskStatus::Implemented
                        ) {
                            let target = if task.status == TaskStatus::Verified {
                                TaskStatus::Ready
                            } else {
                                TaskStatus::Pending
                            };
                            if task.status.can_transition_to(target) {
                                task.status = target;
                            }
                            task.notes.push(format!(
                                "verification invalidated: requirement {} changed at {}",
                                requirement.id,
                                now_rfc3339()
                            ));
                            report.invalidated.push(id.clone());
                        }
                    }
                    if requirement.status != RequirementStatus::Active
                        && !matches!(
                            task.status,
                            TaskStatus::Blocked | TaskStatus::Verified
                        )
                    {
                        task.status = TaskStatus::Blocked;
                        task.notes.push(format!(
                            "requirement is {:?}; task parked",
                            requirement.status
                        ));
                        report.blocked.push(id);
                    }
                }
            }
        }

        for id in &stale_verified {
            if let Some(task) = snapshot.tasks.by_id_mut(id)
                && task.status == TaskStatus::Verified
            {
                task.status = TaskStatus::Ready;
                task.attempts = 0;
                task.updated_at = now_rfc3339();
                task.notes.push(format!(
                    "verification invalidated: source or evidence changed at {}; attempt budget reset for a new verification cycle",
                    now_rfc3339()
                ));
                report.invalidated.push(id.clone());
            }
        }

        snapshot.state.registry_hash = registry_hash;
        snapshot.state.registry_ids = current_ids;
        snapshot.state.registry_entries = requirements
            .requirements
            .iter()
            .map(|requirement| {
                Ok((
                    requirement.id.clone(),
                    requirement_hash(requirement)?,
                ))
            })
            .collect::<Result<_>>()?;
        report.promoted = graph::refresh_readiness(&mut snapshot.tasks);
        Ok(())
    })?;
    Ok(report)
}
