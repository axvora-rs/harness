use super::evidence::stale_gates_without_replacement;
use crate::model::{EvidenceRecord, EvidenceStatus, EvidenceSummary, Fingerprint};
use std::collections::{BTreeMap, BTreeSet};

fn record(task: &str, gate: &str, digest: &str, status: EvidenceStatus) -> EvidenceRecord {
    EvidenceRecord {
        schema: 1,
        id: format!("{task}-{gate}-{digest}"),
        requirement: "REQ-1".to_owned(),
        task: task.to_owned(),
        gate: gate.to_owned(),
        scope: Default::default(),
        level: Default::default(),
        command: Vec::new(),
        exit_code: Some(0),
        status,
        started_at: String::new(),
        finished_at: String::new(),
        duration_ms: 0,
        tool_versions: BTreeMap::new(),
        fingerprint: Fingerprint {
            digest: digest.to_owned(),
            ..Fingerprint::default()
        },
        summary: EvidenceSummary::default(),
        artifacts: Vec::new(),
        limitations: Vec::new(),
        output_tail: String::new(),
    }
}

#[test]
fn superseded_stale_records_do_not_request_another_run() {
    let records = [
        record("TASK-1", "gate-a", "old", EvidenceStatus::Pass),
        record("TASK-1", "gate-a", "current", EvidenceStatus::Pass),
    ];
    let digests = BTreeMap::from([("REQ-1".to_owned(), "current".to_owned())]);

    assert!(stale_gates_without_replacement(&records, &digests).is_empty());
}

#[test]
fn stale_gate_without_current_evidence_is_reported_once() {
    let records = [
        record("TASK-1", "gate-a", "old-1", EvidenceStatus::Pass),
        record("TASK-1", "gate-a", "old-2", EvidenceStatus::Pass),
        record("TASK-1", "gate-b", "old", EvidenceStatus::Pass),
    ];
    let digests = BTreeMap::from([("REQ-1".to_owned(), "current".to_owned())]);

    assert_eq!(
        stale_gates_without_replacement(&records, &digests),
        BTreeSet::from([
            ("TASK-1".to_owned(), "gate-a".to_owned()),
            ("TASK-1".to_owned(), "gate-b".to_owned()),
        ])
    );
}

#[test]
fn a_fresh_failure_supersedes_stale_evidence_but_remains_a_failed_gate() {
    let records = [
        record("TASK-1", "gate-a", "old", EvidenceStatus::Pass),
        record("TASK-1", "gate-a", "current", EvidenceStatus::Fail),
    ];
    let digests = BTreeMap::from([("REQ-1".to_owned(), "current".to_owned())]);

    assert!(stale_gates_without_replacement(&records, &digests).is_empty());
}
