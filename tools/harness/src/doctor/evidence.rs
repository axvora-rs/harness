//! Evidence freshness for tasks marked verified.

use std::collections::{BTreeMap, BTreeSet};

use crate::error::Result;
use crate::evidence;
use crate::model::{EvidenceRecord, EvidenceStatus, RequirementsFile, TaskStatus};
use crate::store::{Harness, EngineSnapshot};

use super::{DoctorReport, Severity};

/// Flag verified tasks whose passing evidence no longer matches the current
/// source fingerprint, and count gates that only have stale evidence.
pub(super) fn check(
    h: &Harness,
    requirements: &RequirementsFile,
    snapshot: &EngineSnapshot,
    report: &mut DoctorReport,
) -> Result<()> {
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
    Ok(())
}

pub(super) fn stale_gates_without_replacement(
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
