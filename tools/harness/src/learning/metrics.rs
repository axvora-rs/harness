//! Learning cost accounting. Overhead is measured; savings are only ever
//! recorded from an explicit application or evaluation report. A strategy
//! that spends more than it saves is surfaced for deprioritization.

use serde::{Deserialize, Serialize};

use super::model::LEARNING_SCHEMA;
use super::store::{LearningPaths, read_doc, write_doc};
use crate::error::Result;
use crate::store::{Harness, now_rfc3339};
use crate::token::estimate_tokens;

/// Aggregate learning telemetry for one project.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct LearningMetrics {
    #[serde(default = "schema")]
    pub schema: u32,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub learning_overhead_tokens: u64,
    #[serde(default)]
    pub retrieved_tokens: u64,
    #[serde(default)]
    pub saved_tokens: u64,
    #[serde(default)]
    pub retrievals: u64,
    #[serde(default)]
    pub applications: u64,
    #[serde(default)]
    pub successes: u64,
    #[serde(default)]
    pub failures: u64,
    #[serde(default)]
    pub curator_runs: u64,
    #[serde(default)]
    pub evaluations: u64,
}

fn schema() -> u32 {
    LEARNING_SCHEMA
}

impl LearningMetrics {
    pub fn load(h: &Harness) -> Result<Self> {
        read_doc(&LearningPaths::new(h.root()).metrics())
    }

    pub fn save(h: &Harness, metrics: &mut Self) -> Result<()> {
        metrics.schema = LEARNING_SCHEMA;
        metrics.updated_at = now_rfc3339();
        write_doc(&LearningPaths::new(h.root()).metrics(), metrics)
    }

    pub fn record_overhead(&mut self, text: &str) {
        let tokens = estimate_tokens(text) as u64;
        self.learning_overhead_tokens = self.learning_overhead_tokens.saturating_add(tokens);
    }

    pub fn record_retrieval(&mut self, tokens: usize) {
        self.retrievals = self.retrievals.saturating_add(1);
        self.retrieved_tokens = self.retrieved_tokens.saturating_add(tokens as u64);
    }

    pub fn record_application(&mut self, success: bool, saved_tokens: u64) {
        self.applications = self.applications.saturating_add(1);
        if success {
            self.successes = self.successes.saturating_add(1);
        } else {
            self.failures = self.failures.saturating_add(1);
        }
        self.saved_tokens = self.saved_tokens.saturating_add(saved_tokens);
    }

    pub fn report(&self) -> MetricsReport {
        let measured_applications = self.applications;
        let ratio = if self.learning_overhead_tokens == 0 {
            None
        } else {
            Some(self.saved_tokens as f32 / self.learning_overhead_tokens as f32)
        };
        let recommendation = if measured_applications == 0 {
            "insufficient-data: no learned knowledge has been applied yet"
        } else if self.saved_tokens > self.learning_overhead_tokens {
            "retain: measured savings exceed learning overhead"
        } else if measured_applications >= 5 {
            "deprioritize: measured savings do not exceed learning overhead"
        } else {
            "measure: too few applications to judge"
        };
        MetricsReport {
            learning_overhead_tokens: self.learning_overhead_tokens,
            retrieved_tokens: self.retrieved_tokens,
            saved_tokens: self.saved_tokens,
            retrievals: self.retrievals,
            applications: measured_applications,
            success_rate: if measured_applications == 0 {
                None
            } else {
                Some(self.successes as f32 / measured_applications as f32)
            },
            retrieval_application_rate: if self.retrievals == 0 {
                None
            } else {
                Some(measured_applications as f32 / self.retrievals as f32)
            },
            savings_ratio: ratio,
            recommendation: recommendation.to_owned(),
        }
    }
}

/// Human- and JSON-friendly summary of the metrics.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct MetricsReport {
    pub learning_overhead_tokens: u64,
    pub retrieved_tokens: u64,
    pub saved_tokens: u64,
    pub retrievals: u64,
    pub applications: u64,
    pub success_rate: Option<f32>,
    /// Lower bound on retrieval precision: applications / retrievals.
    pub retrieval_application_rate: Option<f32>,
    pub savings_ratio: Option<f32>,
    pub recommendation: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn savings_are_not_invented() {
        let metrics = LearningMetrics::default();
        let report = metrics.report();
        assert_eq!(report.saved_tokens, 0);
        assert!(report.recommendation.starts_with("insufficient-data"));
    }

    #[test]
    fn overhead_uses_the_context_estimator() {
        let mut metrics = LearningMetrics::default();
        metrics.record_overhead("retry the HTTP client on timeout");
        assert_eq!(
            metrics.learning_overhead_tokens,
            estimate_tokens("retry the HTTP client on timeout") as u64
        );
    }

    #[test]
    fn high_cost_low_value_strategy_is_deprioritized() {
        let mut metrics = LearningMetrics::default();
        metrics.record_overhead(&"x ".repeat(1000));
        for _ in 0..5 {
            metrics.record_application(false, 0);
        }
        assert!(metrics.report().recommendation.starts_with("deprioritize"));
    }
}
