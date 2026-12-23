//! Presentation and parsing helpers for `learn` commands.

use super::{Harness, HarnessError, Result, print_json};
use crate::learning::artifact::KnowledgeArtifact;
use crate::learning::record::{ApiUsage, FailedApproach, Measurement};
use crate::learning::{self, retrieval};

pub(super) fn read_run(path: &std::path::Path) -> Result<learning::evaluation::RunReport> {
    let text = std::fs::read_to_string(path)?;
    learning::evaluation::parse_run(&text)
}

pub(super) fn parse_api(entry: &str) -> ApiUsage {
    let (capability, api) = entry.split_once("::").unwrap_or(("general", entry));
    ApiUsage {
        capability: capability.trim().to_owned(),
        api: api.trim().to_owned(),
        axvora_version: None,
    }
}

pub(super) fn parse_failed(entry: &str) -> FailedApproach {
    let (approach, error_class) = entry.split_once("::").unwrap_or((entry, "unknown"));
    FailedApproach {
        approach: approach.trim().to_owned(),
        error_class: error_class.trim().to_owned(),
        resolution: None,
    }
}

pub(super) fn parse_measurement(entry: &str) -> Measurement {
    let mut parts = entry.split_whitespace();
    let (metric, value) = parts
        .next()
        .and_then(|pair| pair.split_once('='))
        .unwrap_or((entry, ""));
    Measurement {
        metric: metric.trim().to_owned(),
        value: value.trim().to_owned(),
        unit: parts.next().unwrap_or("").to_owned(),
    }
}

pub(super) fn show(h: &Harness, id: &str, full: bool, json: bool) -> Result<()> {
    if id.starts_with("EXP-") {
        let experiences = learning::experience::list(h)?;
        let experience = experiences
            .iter()
            .find(|experience| experience.id == id)
            .ok_or_else(|| HarnessError::Usage(format!("unknown experience {id}")))?;
        if json {
            return print_json(experience);
        }
        println!(
            "{} [{}] {}",
            experience.id,
            experience.kind.as_str(),
            experience.summary
        );
        println!("  task: {}", experience.source_task);
        println!("  scope: {}", experience.scope.label());
        println!("  revision: {}", experience.repository_revision);
        println!("  axvora: {}", experience.axvora_version);
        println!("  evidence: {}", experience.evidence_ids.join(", "));
        return Ok(());
    }
    let artifact = retrieval::activate(h, id)?;
    if json {
        return print_json(&artifact);
    }
    print_artifact(&artifact, full);
    Ok(())
}

fn print_artifact(artifact: &KnowledgeArtifact, full: bool) {
    println!(
        "{} [{} {}] {}",
        artifact.id,
        artifact.kind.as_str(),
        artifact.state.as_str(),
        artifact.title
    );
    println!("  summary: {}", artifact.summary);
    println!("  scope: {}", artifact.scope.label());
    println!(
        "  provenance: task {} revision {} axvora {} evidence {}",
        artifact.provenance.source_task,
        artifact.provenance.repository_revision,
        artifact.provenance.axvora_version,
        artifact.provenance.evidence_ids.join(", ")
    );
    println!("  revision: {}", artifact.revision);
    if let Some(approval) = &artifact.approval {
        println!("  approved by {}: {}", approval.actor, approval.rationale);
    }
    if let Some(quarantine) = &artifact.quarantine {
        println!("  quarantine: {}", quarantine.reason);
    }
    println!(
        "  effectiveness: retrieved {}, applied {}, success {:?}",
        artifact.effectiveness.retrievals,
        artifact.effectiveness.applications,
        artifact.effectiveness.success_rate()
    );
    if full {
        println!("\n{}", artifact.content);
    }
}
