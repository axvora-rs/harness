//! PAST-Bench-inspired A/B analysis for learned knowledge. The harness does
//! not invent runs: callers supply real baseline and treatment reports from
//! separate agent sessions, and the analyzer refuses to attribute gains when
//! the treatment never retrieved or applied learned knowledge.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// One task in an evaluation run.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct TaskRun {
    pub id: String,
    #[serde(default)]
    pub completed: bool,
    #[serde(default)]
    pub repeated_errors: u32,
    #[serde(default)]
    pub api_checks: u32,
    #[serde(default)]
    pub api_errors: u32,
    #[serde(default)]
    pub first_pass_compile: bool,
    #[serde(default)]
    pub tokens: u64,
    #[serde(default)]
    pub tool_calls: u64,
    #[serde(default)]
    pub duration_secs: u64,
    #[serde(default)]
    pub manual_interventions: u32,
    #[serde(default)]
    pub regressions: u32,
    #[serde(default)]
    pub skills_reused: u32,
}

/// What the learning system did during a run.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct LearningUsage {
    /// Artifacts extracted or proposed during the run.
    #[serde(default)]
    pub extracted_artifact_ids: Vec<String>,
    /// Artifacts present in the durable catalog when the run started.
    #[serde(default)]
    pub persisted_artifact_ids: Vec<String>,
    #[serde(default)]
    pub retrieved_artifact_ids: Vec<String>,
    #[serde(default)]
    pub applied_artifact_ids: Vec<String>,
    #[serde(default)]
    pub overhead_tokens: u64,
}

/// A complete run from one agent configuration.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct RunReport {
    pub label: String,
    #[serde(default)]
    pub tasks: Vec<TaskRun>,
    #[serde(default)]
    pub learning: LearningUsage,
}

/// Aggregate run rates.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct RunSummary {
    pub tasks: usize,
    pub completion_rate: f64,
    pub first_pass_compile_rate: f64,
    pub api_correctness: Option<f64>,
    pub repeated_errors: f64,
    pub tokens: f64,
    pub tool_calls: f64,
    pub duration_secs: f64,
    pub manual_interventions: f64,
    pub regressions: f64,
    pub skills_reused: f64,
    pub learning_overhead_tokens: f64,
    pub retrieval_precision: Option<f64>,
}

/// One metric's baseline/treatment comparison.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct MetricDelta {
    pub baseline: f64,
    pub treatment: f64,
    pub delta: f64,
    pub higher_is_better: bool,
    pub improved: bool,
}

/// Overall verdict for an A/B pair.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Improved,
    Regressed,
    Inconclusive,
    NotAttributable,
}

/// Reproducible A/B analysis output.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct AnalysisReport {
    pub baseline: RunSummary,
    pub treatment: RunSummary,
    pub metrics: BTreeMap<String, MetricDelta>,
    pub mechanism_evidence: bool,
    pub attribution: String,
    pub verdict: Verdict,
    pub notes: Vec<String>,
}

/// Summarize a run.
pub fn summarize(run: &RunReport) -> RunSummary {
    let tasks = run.tasks.len();
    let total = tasks.max(1) as f64;
    let completed = run.tasks.iter().filter(|task| task.completed).count() as f64;
    let compiled = run
        .tasks
        .iter()
        .filter(|task| task.first_pass_compile)
        .count() as f64;
    let api_checks: u32 = run.tasks.iter().map(|task| task.api_checks).sum();
    let api_errors: u32 = run.tasks.iter().map(|task| task.api_errors).sum();
    let retrieved: BTreeSet<&str> = run
        .learning
        .retrieved_artifact_ids
        .iter()
        .map(String::as_str)
        .collect();
    let applied: BTreeSet<&str> = run
        .learning
        .applied_artifact_ids
        .iter()
        .map(String::as_str)
        .collect();
    let retrieval_precision = if retrieved.is_empty() {
        None
    } else {
        Some(applied.intersection(&retrieved).count() as f64 / retrieved.len() as f64)
    };
    RunSummary {
        tasks,
        completion_rate: completed / total,
        first_pass_compile_rate: compiled / total,
        api_correctness: (api_checks > 0)
            .then(|| 1.0 - f64::from(api_errors.min(api_checks)) / f64::from(api_checks)),
        repeated_errors: run
            .tasks
            .iter()
            .map(|task| task.repeated_errors as f64)
            .sum(),
        tokens: run.tasks.iter().map(|task| task.tokens as f64).sum(),
        tool_calls: run.tasks.iter().map(|task| task.tool_calls as f64).sum(),
        duration_secs: run.tasks.iter().map(|task| task.duration_secs as f64).sum(),
        manual_interventions: run
            .tasks
            .iter()
            .map(|task| task.manual_interventions as f64)
            .sum(),
        regressions: run.tasks.iter().map(|task| task.regressions as f64).sum(),
        skills_reused: run.tasks.iter().map(|task| task.skills_reused as f64).sum(),
        learning_overhead_tokens: run.learning.overhead_tokens as f64,
        retrieval_precision,
    }
}

/// Compare two real runs. Never assumes causality from correlation.
pub fn analyze(baseline: &RunReport, treatment: &RunReport) -> AnalysisReport {
    let baseline_ids: BTreeSet<&str> = baseline.tasks.iter().map(|task| task.id.as_str()).collect();
    let treatment_ids: BTreeSet<&str> = treatment
        .tasks
        .iter()
        .map(|task| task.id.as_str())
        .collect();
    let baseline_summary = summarize(baseline);
    let treatment_summary = summarize(treatment);
    let mut notes = Vec::new();
    let comparable = !baseline_ids.is_empty() && baseline_ids == treatment_ids;
    if !comparable {
        notes.push("runs are not comparable: the task sets differ or are empty".to_owned());
    }
    if !baseline.learning.applied_artifact_ids.is_empty() {
        notes.push(
            "baseline also applied learned knowledge; a clean attribution needs a naive baseline"
                .to_owned(),
        );
    }

    let mut metrics = BTreeMap::new();
    let pairs: [(&str, f64, f64, bool); 10] = [
        (
            "completion_rate",
            baseline_summary.completion_rate,
            treatment_summary.completion_rate,
            true,
        ),
        (
            "first_pass_compile_rate",
            baseline_summary.first_pass_compile_rate,
            treatment_summary.first_pass_compile_rate,
            true,
        ),
        (
            "repeated_errors",
            baseline_summary.repeated_errors,
            treatment_summary.repeated_errors,
            false,
        ),
        (
            "tokens",
            baseline_summary.tokens,
            treatment_summary.tokens,
            false,
        ),
        (
            "tool_calls",
            baseline_summary.tool_calls,
            treatment_summary.tool_calls,
            false,
        ),
        (
            "duration_secs",
            baseline_summary.duration_secs,
            treatment_summary.duration_secs,
            false,
        ),
        (
            "manual_interventions",
            baseline_summary.manual_interventions,
            treatment_summary.manual_interventions,
            false,
        ),
        (
            "regressions",
            baseline_summary.regressions,
            treatment_summary.regressions,
            false,
        ),
        (
            "skills_reused",
            baseline_summary.skills_reused,
            treatment_summary.skills_reused,
            true,
        ),
        (
            "learning_overhead_tokens",
            baseline_summary.learning_overhead_tokens,
            treatment_summary.learning_overhead_tokens,
            false,
        ),
    ];
    for (name, base, treat, higher_is_better) in pairs {
        let delta = treat - base;
        let improved = if higher_is_better {
            delta > 0.0
        } else {
            delta < 0.0
        };
        metrics.insert(
            name.to_owned(),
            MetricDelta {
                baseline: base,
                treatment: treat,
                delta,
                higher_is_better,
                improved,
            },
        );
    }

    let optional_pairs: [(&str, Option<f64>, Option<f64>); 2] = [
        (
            "api_correctness",
            baseline_summary.api_correctness,
            treatment_summary.api_correctness,
        ),
        (
            "retrieval_precision",
            baseline_summary.retrieval_precision,
            treatment_summary.retrieval_precision,
        ),
    ];
    for (name, base, treat) in optional_pairs {
        match (base, treat) {
            (Some(base), Some(treat)) => {
                metrics.insert(
                    name.to_owned(),
                    MetricDelta {
                        baseline: base,
                        treatment: treat,
                        delta: treat - base,
                        higher_is_better: true,
                        improved: treat > base,
                    },
                );
            }
            _ => notes.push(format!(
                "{name} is not comparable: the metric is undefined in one run"
            )),
        }
    }

    let treatment_retrieved: BTreeSet<&str> = treatment
        .learning
        .retrieved_artifact_ids
        .iter()
        .map(String::as_str)
        .collect();
    let treatment_applied: BTreeSet<&str> = treatment
        .learning
        .applied_artifact_ids
        .iter()
        .map(String::as_str)
        .collect();
    let treatment_persisted: BTreeSet<&str> = treatment
        .learning
        .persisted_artifact_ids
        .iter()
        .map(String::as_str)
        .collect();
    let retrieval_chain = treatment_applied.is_subset(&treatment_retrieved);
    let persistence_chain =
        treatment_persisted.is_empty() || treatment_applied.is_subset(&treatment_persisted);
    let applied = !treatment_applied.is_empty() && retrieval_chain && persistence_chain;
    if treatment_summary.skills_reused > 0.0 && treatment_applied.is_empty() {
        notes.push(
            "skill reuse was reported without artifact ids; the learning mechanism is unverified"
                .to_owned(),
        );
    }
    if !retrieval_chain {
        notes.push("applied artifacts were not retrieved first".to_owned());
    }
    if !persistence_chain {
        notes.push("applied artifacts were not in the durable catalog".to_owned());
    }
    let mechanism_evidence = applied;
    let attribution = if !comparable {
        "no attribution: runs are not comparable".to_owned()
    } else if !applied {
        "no attribution: the treatment run never applied learned knowledge".to_owned()
    } else {
        "knowledge was retrieved and applied in the treatment run; improvements are consistent with the learning mechanism but not proof of it"
            .to_owned()
    };
    let completion_up = metrics
        .get("completion_rate")
        .is_some_and(|metric| metric.delta > 0.0);
    let completion_down = metrics
        .get("completion_rate")
        .is_some_and(|metric| metric.delta < 0.0);
    let regressions_up = metrics
        .get("regressions")
        .is_some_and(|metric| metric.delta > 0.0);
    let verdict = if !comparable {
        Verdict::Inconclusive
    } else if !applied {
        Verdict::NotAttributable
    } else if completion_down || regressions_up {
        Verdict::Regressed
    } else if completion_up
        || metrics
            .get("repeated_errors")
            .is_some_and(|metric| metric.delta < 0.0)
    {
        Verdict::Improved
    } else {
        Verdict::Inconclusive
    };

    AnalysisReport {
        baseline: baseline_summary,
        treatment: treatment_summary,
        metrics,
        mechanism_evidence,
        attribution,
        verdict,
        notes,
    }
}

/// Parse a run report from JSON.
pub fn parse_run(text: &str) -> crate::error::Result<RunReport> {
    Ok(serde_json::from_str(text)?)
}
