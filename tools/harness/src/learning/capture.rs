//! Sanitization and fingerprinting of captured experiences. Kept separate
//! from lifecycle orchestration so each file stays within the size budget.

use serde_json::json;

use super::record::{Experience, RedactionSummary};
use super::sanitize::{Sanitized, sanitize_text};
use super::store::new_id;
use crate::error::Result;
use crate::store::sha256_hex;

fn sanitize_field(value: &str, max: usize, summary: &mut RedactionSummary) -> String {
    let Sanitized {
        text,
        redactions,
        truncated,
        dropped_chars,
    } = sanitize_text(value, max);
    summary.redacted_fields = summary.redacted_fields.saturating_add(redactions);
    summary.truncated_fields = summary
        .truncated_fields
        .saturating_add(u32::from(truncated));
    summary.dropped_chars = summary.dropped_chars.saturating_add(dropped_chars);
    text.trim().to_owned()
}

fn sanitize_list(values: &mut Vec<String>, max: usize, summary: &mut RedactionSummary) {
    for value in values.iter_mut() {
        *value = sanitize_field(value, max, summary);
    }
    values.retain(|value| !value.is_empty());
    cap_list(values, 64, summary);
}

fn cap_list<T>(values: &mut Vec<T>, max: usize, summary: &mut RedactionSummary) {
    if values.len() > max {
        summary.truncated_fields = summary
            .truncated_fields
            .saturating_add((values.len() - max) as u32);
        values.truncate(max);
    }
}

/// Sanitize every free-text field of an experience in place.
pub fn sanitize_experience(experience: &mut Experience) {
    let mut summary = RedactionSummary::default();
    experience.summary = sanitize_field(&experience.summary, 2_000, &mut summary);
    if let Some(requirement) = &experience.business_requirement {
        experience.business_requirement = Some(sanitize_field(requirement, 500, &mut summary));
    }
    sanitize_list(&mut experience.selected_capabilities, 200, &mut summary);
    sanitize_list(&mut experience.evidence_ids, 200, &mut summary);
    let implementation = &mut experience.implementation;
    for list in [
        &mut implementation.decisions,
        &mut implementation.successful_patterns,
        &mut implementation.error_classifications,
        &mut implementation.verified_fixes,
        &mut implementation.architecture_decisions,
        &mut implementation.manual_corrections,
    ] {
        sanitize_list(list, 1_000, &mut summary);
    }
    for usage in &mut implementation.api_usage {
        usage.capability = sanitize_field(&usage.capability, 200, &mut summary);
        usage.api = sanitize_field(&usage.api, 500, &mut summary);
    }
    cap_list(&mut implementation.api_usage, 32, &mut summary);
    cap_list(&mut implementation.failed_approaches, 32, &mut summary);
    cap_list(&mut implementation.test_results, 64, &mut summary);
    cap_list(
        &mut implementation.performance_measurements,
        32,
        &mut summary,
    );
    for failed in &mut implementation.failed_approaches {
        failed.approach = sanitize_field(&failed.approach, 1_000, &mut summary);
        failed.error_class = sanitize_field(&failed.error_class, 200, &mut summary);
        failed.resolution = failed
            .resolution
            .as_deref()
            .map(|value| sanitize_field(value, 1_000, &mut summary));
    }
    for result in &mut implementation.test_results {
        result.name = sanitize_field(&result.name, 300, &mut summary);
        result.status = sanitize_field(&result.status, 100, &mut summary);
    }
    for measurement in &mut implementation.performance_measurements {
        measurement.metric = sanitize_field(&measurement.metric, 200, &mut summary);
        measurement.value = sanitize_field(&measurement.value, 200, &mut summary);
        measurement.unit = sanitize_field(&measurement.unit, 50, &mut summary);
    }
    experience.redaction.merge(summary);
}

pub(super) fn next_experience_id(fingerprint: &str) -> String {
    new_id("EXP", fingerprint, |_| false)
}

/// Deterministic fingerprint of the reusable content of an experience.
pub fn experience_fingerprint(experience: &Experience) -> Result<String> {
    let canonical = json!({
        "kind": experience.kind,
        "task": experience.source_task,
        "scope": experience.scope,
        "summary": super::sanitize::canonical(&experience.summary),
        "capabilities": experience.selected_capabilities,
        "decisions": experience.implementation.decisions,
        "patterns": experience.implementation.successful_patterns,
        "failed": experience.implementation.failed_approaches,
        "fixes": experience.implementation.verified_fixes,
        "evidence": experience.evidence_ids,
    });
    Ok(sha256_hex(&serde_json::to_vec(&canonical)?))
}
