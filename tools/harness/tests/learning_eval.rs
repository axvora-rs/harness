//! Evaluation analyzer tests kept as an integration test so the analyzer
//! module stays within the file-size budget.

use axvora_harness::learning::evaluation::{LearningUsage, RunReport, TaskRun, Verdict, analyze};

fn run(label: &str, applied: &[&str], tokens: u64, completed: bool) -> RunReport {
    RunReport {
        label: label.to_owned(),
        tasks: vec![TaskRun {
            id: "T-1".to_owned(),
            completed,
            repeated_errors: if completed { 0 } else { 3 },
            api_checks: 10,
            api_errors: if completed { 0 } else { 2 },
            first_pass_compile: completed,
            tokens,
            tool_calls: 20,
            duration_secs: 100,
            manual_interventions: if completed { 0 } else { 2 },
            regressions: 0,
            skills_reused: applied.len() as u32,
        }],
        learning: LearningUsage {
            extracted_artifact_ids: applied.iter().map(|id| (*id).to_owned()).collect(),
            persisted_artifact_ids: applied.iter().map(|id| (*id).to_owned()).collect(),
            retrieved_artifact_ids: applied.iter().map(|id| (*id).to_owned()).collect(),
            applied_artifact_ids: applied.iter().map(|id| (*id).to_owned()).collect(),
            overhead_tokens: 50,
        },
    }
}

#[test]
fn improvement_without_mechanism_is_not_attributed() {
    let baseline = run("baseline", &[], 1000, false);
    let treatment = run("treatment", &[], 800, true);
    let report = analyze(&baseline, &treatment);
    assert_eq!(report.verdict, Verdict::NotAttributable);
    assert!(!report.mechanism_evidence);
}

#[test]
fn applied_knowledge_with_better_outcomes_is_improved() {
    let baseline = run("baseline", &[], 1000, false);
    let treatment = run("treatment", &["KB-1"], 800, true);
    let report = analyze(&baseline, &treatment);
    assert_eq!(report.verdict, Verdict::Improved);
    assert!(report.mechanism_evidence);
    assert!(
        report
            .notes
            .iter()
            .any(|note| note.contains("retrieval_precision"))
    );
}

#[test]
fn mismatched_task_sets_are_inconclusive() {
    let baseline = run("baseline", &[], 1000, true);
    let mut treatment = run("treatment", &["KB-1"], 800, true);
    treatment.tasks[0].id = "T-2".to_owned();
    assert_eq!(
        analyze(&baseline, &treatment).verdict,
        Verdict::Inconclusive
    );
}
