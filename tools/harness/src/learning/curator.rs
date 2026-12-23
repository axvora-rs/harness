//! Deterministic knowledge curator. Consolidates duplicates, detects
//! contradictions, expires version-stale knowledge, quarantines unsafe
//! records, tracks effectiveness, and archives past the retention window.
//!
//! Agent-assisted semantic analysis is optional and arrives as a structured
//! contract; the curator never calls a model and never edits harness policy.

use std::collections::BTreeSet;

use std::fs;

use super::artifact::KnowledgeArtifact;
use super::curator_scan::{find_contradictions, find_duplicates};
pub use super::curator_state::CuratorReport;
use super::curator_state::load_state;
use super::metrics::LearningMetrics;
use super::model::{LEARNING_SCHEMA, LifecycleState};
use super::provenance::{Compatibility, compatibility, instruction_marker, require_artifact};
use super::store::{
    LearningPaths, read_artifacts, read_experiences, write_artifacts, write_doc, write_history,
};
use super::time::age_days;
use crate::error::Result;
use crate::store::{Harness, now_rfc3339};

/// One curator invocation's inputs.
#[derive(Clone, Debug, Default)]
pub struct CuratorOptions {
    pub dry_run: bool,
    pub current_version: Option<String>,
    /// Deterministic clock for tests.
    pub now: Option<String>,
}

/// Run one deterministic curation pass.
pub fn run(h: &Harness, options: CuratorOptions) -> Result<CuratorReport> {
    h.with_exclusive_lock(|| {
        let config = &h.config_file.learning;
        config.validate()?;
        let now = options.now.clone().unwrap_or_else(now_rfc3339);
        let current_version = options
            .current_version
            .clone()
            .or_else(|| super::experience::detect_axvora_version(h.root()).ok())
            .unwrap_or_default();
        let experiences = read_experiences(h)?;
        let pinned: BTreeSet<String> = super::pins::read(h)?.ids.into_iter().collect();
        let mut store = read_artifacts(h)?;
        let mut report = CuratorReport {
            dry_run: options.dry_run,
            ..CuratorReport::default()
        };
        let threshold = config.duplicate_threshold();

        for artifact in &mut store.artifacts {
            report.checked = report.checked.saturating_add(1);
            curate_one(
                h,
                artifact,
                &experiences.experiences,
                &current_version,
                &now,
                config.stale_after_days,
                config.archive_after_days,
                pinned.contains(&artifact.id),
                options.dry_run,
                &mut report,
            )?;
        }

        for duplicate in find_duplicates(&store.artifacts, threshold) {
            // Pins protect artifacts from lifecycle transitions and pruning,
            // never from a security-relevant conflict quarantine.
            if !duplicate.conflict
                && (pinned.contains(&duplicate.loser) || pinned.contains(&duplicate.winner))
            {
                continue;
            }
            let Some(loser) = store.by_id_mut(&duplicate.loser) else {
                continue;
            };
            if duplicate.conflict {
                quarantine(
                    h,
                    loser,
                    &format!("possible duplicate conflict with {}", duplicate.winner),
                    options.dry_run,
                )?;
                report.duplicate_conflicts = report.duplicate_conflicts.saturating_add(1);
                report.notes.push(format!(
                    "{} conflicts with {}",
                    duplicate.loser, duplicate.winner
                ));
            } else if loser.state.can_transition_to(LifecycleState::Superseded) {
                if !options.dry_run {
                    write_history(h, loser)?;
                }
                loser.revision = loser.revision.saturating_add(1);
                loser.updated_at = now.clone();
                loser.state = LifecycleState::Superseded;
                loser.superseded_by = Some(duplicate.winner.clone());
                report.duplicates_merged = report.duplicates_merged.saturating_add(1);
            }
        }

        for (id, reason) in find_contradictions(&store.artifacts) {
            let Some(artifact) = store.by_id_mut(&id) else {
                continue;
            };
            quarantine(h, artifact, &reason, options.dry_run)?;
            report.contradictions_quarantined = report.contradictions_quarantined.saturating_add(1);
        }

        for artifact in &mut store.artifacts {
            if pinned.contains(&artifact.id) {
                continue;
            }
            if artifact.state == LifecycleState::Stale
                && age_days(&artifact.updated_at, &now)
                    .is_some_and(|days| days >= config.archive_after_days as i64)
                && artifact.state.can_transition_to(LifecycleState::Archived)
            {
                if !options.dry_run {
                    write_history(h, artifact)?;
                }
                artifact.revision = artifact.revision.saturating_add(1);
                artifact.updated_at = now.clone();
                artifact.state = LifecycleState::Archived;
                report.archived = report.archived.saturating_add(1);
            }
        }

        let before = store.artifacts.len();
        store.artifacts.retain(|artifact| {
            if pinned.contains(&artifact.id) {
                return true;
            }
            let expired = matches!(
                artifact.state,
                LifecycleState::Archived | LifecycleState::Rejected | LifecycleState::Superseded
            ) && age_days(&artifact.updated_at, &now)
                .is_some_and(|days| days >= config.retention_days as i64);
            if expired && !options.dry_run {
                let _ = fs::remove_dir_all(LearningPaths::new(h.root()).history_dir(&artifact.id));
            }
            !expired
        });
        report.pruned = report
            .pruned
            .saturating_add((before - store.artifacts.len()) as u32);

        if !options.dry_run {
            write_artifacts(h, &mut store)?;
            let mut metrics = LearningMetrics::load(h)?;
            metrics.curator_runs = metrics.curator_runs.saturating_add(1);
            LearningMetrics::save(h, &mut metrics)?;
            let mut state = load_state(h)?;
            state.schema = LEARNING_SCHEMA;
            state.last_run_at = Some(now);
            state.run_count = state.run_count.saturating_add(1);
            state.last_summary = Some(report.summary());
            state.current_axvora_version = Some(current_version);
            write_doc(&LearningPaths::new(h.root()).curator_state(), &state)?;
        }
        Ok(report)
    })
}

#[allow(clippy::too_many_arguments)]
fn curate_one(
    h: &Harness,
    artifact: &mut KnowledgeArtifact,
    experiences: &[super::record::Experience],
    current_version: &str,
    now: &str,
    stale_after_days: u64,
    archive_after_days: u64,
    pinned: bool,
    dry_run: bool,
    report: &mut CuratorReport,
) -> Result<()> {
    if artifact.state.is_terminal() {
        return Ok(());
    }
    if let Err(error) = require_artifact(artifact, experiences) {
        quarantine(h, artifact, &error.to_string(), dry_run)?;
        report.quarantined = report.quarantined.saturating_add(1);
        return Ok(());
    }
    if instruction_marker(&artifact.content).is_some() {
        quarantine(
            h,
            artifact,
            "instruction-like content in learned knowledge",
            dry_run,
        )?;
        report.quarantined = report.quarantined.saturating_add(1);
        return Ok(());
    }
    let version_state = compatibility(&artifact.applicability.axvora_versions, current_version);
    let version_stale = version_state == Compatibility::Incompatible
        || (!current_version.is_empty()
            && !artifact.provenance.axvora_version.is_empty()
            && !super::provenance::version_matches(
                &artifact.provenance.axvora_version,
                current_version,
            )
            && artifact.applicability.axvora_versions.is_empty());
    let expired = artifact
        .revalidate_after
        .as_deref()
        .or(artifact.expires_at.as_deref())
        .is_some_and(|deadline| deadline <= now);
    if (version_stale || expired)
        && matches!(
            artifact.state,
            LifecycleState::Active | LifecycleState::Approved
        )
    {
        transition(h, artifact, LifecycleState::Stale, now, dry_run)?;
        report.stale = report.stale.saturating_add(1);
        report.notes.push(format!(
            "{} marked stale ({})",
            artifact.id,
            if version_stale {
                "version drift"
            } else {
                "revalidation deadline"
            }
        ));
    }
    if artifact.state == LifecycleState::Active && !pinned {
        let ineffective = artifact
            .effectiveness
            .success_rate()
            .is_some_and(|rate| rate < 0.34)
            && artifact.effectiveness.applications >= 3;
        if ineffective {
            transition(h, artifact, LifecycleState::Stale, now, dry_run)?;
            report.ineffective = report.ineffective.saturating_add(1);
            report
                .notes
                .push(format!("{} is ineffective and was deprecated", artifact.id));
        } else if artifact.effectiveness.applications == 0
            && artifact.effectiveness.retrievals >= 10
            && age_days(&artifact.created_at, now)
                .is_some_and(|days| days >= stale_after_days as i64)
        {
            transition(h, artifact, LifecycleState::Stale, now, dry_run)?;
            report.unused = report.unused.saturating_add(1);
            report
                .notes
                .push(format!("{} was retrieved but never applied", artifact.id));
        }
    }
    if artifact.state == LifecycleState::Stale
        && !pinned
        && age_days(&artifact.updated_at, now).is_some_and(|days| days >= archive_after_days as i64)
    {
        transition(h, artifact, LifecycleState::Archived, now, dry_run)?;
        report.archived = report.archived.saturating_add(1);
    }
    Ok(())
}

fn transition(
    h: &Harness,
    artifact: &mut KnowledgeArtifact,
    next: LifecycleState,
    now: &str,
    dry_run: bool,
) -> Result<bool> {
    if artifact.state == next || !artifact.state.can_transition_to(next) {
        return Ok(false);
    }
    if !dry_run {
        write_history(h, artifact)?;
    }
    artifact.revision = artifact.revision.saturating_add(1);
    artifact.updated_at = now.to_owned();
    artifact.state = next;
    Ok(true)
}

fn quarantine(
    h: &Harness,
    artifact: &mut KnowledgeArtifact,
    reason: &str,
    dry_run: bool,
) -> Result<()> {
    if matches!(
        artifact.state,
        LifecycleState::Quarantined
            | LifecycleState::Rejected
            | LifecycleState::Archived
            | LifecycleState::Superseded
    ) {
        return Ok(());
    }
    if !dry_run {
        write_history(h, artifact)?;
    }
    artifact.revision = artifact.revision.saturating_add(1);
    artifact.updated_at = now_rfc3339();
    artifact.state = LifecycleState::Quarantined;
    artifact.quarantine = Some(super::artifact::Quarantine {
        reason: reason.chars().take(500).collect(),
        at: artifact.updated_at.clone(),
        by: super::artifact::Actor::Curator,
    });
    Ok(())
}
