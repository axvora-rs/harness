//! Matched A/B/C/D evaluation descriptors for task-scoped runtime isolation.
//!
//! These descriptors pin everything that would make a comparison unfair: the
//! same model, task, verification criteria, and initial session state. They do
//! not run inference and do not change any budget; token measurements stay
//! HOLD until live inference is separately authorized.

use serde::Serialize;

use crate::routing::RouteRequest;

/// One comparison arm.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EvaluationArm {
    /// Existing inherited environment.
    A,
    /// Isolated task-scoped environment.
    B,
    /// Isolated environment plus adaptive skill and MCP routing.
    C,
    /// C plus optional Decision reranking.
    D,
}

impl EvaluationArm {
    /// Every arm in order.
    pub const ALL: [Self; 4] = [Self::A, Self::B, Self::C, Self::D];

    /// Stable arm identifier.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::B => "B",
            Self::C => "C",
            Self::D => "D",
        }
    }

    /// What the arm isolates or adds.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::A => "existing inherited environment",
            Self::B => "isolated task-scoped environment",
            Self::C => "adaptive skill and MCP routing",
            Self::D => "optional Decision reranking",
        }
    }

    /// Whether the arm uses the adaptive routing pipeline.
    #[must_use]
    pub const fn uses_adaptive_routing(self) -> bool {
        matches!(self, Self::C | Self::D)
    }

    /// Whether the arm explicitly enables Decision reranking. The routing
    /// default stays disabled for every arm.
    #[must_use]
    pub const fn uses_decision_rerank(self) -> bool {
        matches!(self, Self::D)
    }
}

/// One arm as recorded in a reproducible evaluation plan.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ArmDescriptor {
    pub arm: EvaluationArm,
    pub id: &'static str,
    pub label: &'static str,
    pub adaptive_routing: bool,
    pub decision_rerank: bool,
    /// Always false here: measuring needs separate live authorization.
    pub live_measurement: bool,
    pub measurement_status: &'static str,
}

/// A matched comparison plan. Budgets are deliberately absent: no arm may
/// change one automatically.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct MatchedEvaluation {
    pub model: String,
    pub task: String,
    pub verification: Vec<String>,
    pub initial_state: String,
    pub arms: Vec<ArmDescriptor>,
}

impl MatchedEvaluation {
    /// Build the four matched arms for one model and task.
    #[must_use]
    pub fn new(
        model: impl Into<String>,
        task: impl Into<String>,
        verification: Vec<String>,
        initial_state: impl Into<String>,
    ) -> Self {
        let arms = EvaluationArm::ALL
            .into_iter()
            .map(|arm| ArmDescriptor {
                arm,
                id: arm.id(),
                label: arm.label(),
                adaptive_routing: arm.uses_adaptive_routing(),
                decision_rerank: arm.uses_decision_rerank(),
                live_measurement: false,
                measurement_status: "hold: separate live inference authorization required",
            })
            .collect();
        Self {
            model: model.into(),
            task: task.into(),
            verification,
            initial_state: initial_state.into(),
            arms,
        }
    }

    /// The routing request for one arm. Decision reranking is only requested
    /// by arm D; every other arm keeps the pipeline default.
    #[must_use]
    pub fn route_request(&self, arm: EvaluationArm) -> RouteRequest {
        RouteRequest {
            use_decision_rerank: arm.uses_decision_rerank(),
            ..RouteRequest::new(self.task.clone())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{EvaluationArm, MatchedEvaluation};

    #[test]
    fn all_arms_share_the_task_and_keep_measurement_on_hold() {
        let evaluation = MatchedEvaluation::new(
            "ollama/qwen",
            "fix the parser",
            vec!["cargo test".to_owned()],
            "clean session",
        );
        assert_eq!(evaluation.arms.len(), 4);
        assert!(evaluation.arms.iter().all(|arm| !arm.live_measurement));
        assert!(
            evaluation
                .arms
                .iter()
                .all(|arm| !arm.decision_rerank || arm.arm == EvaluationArm::D)
        );
    }

    #[test]
    fn decision_rerank_is_only_requested_by_arm_d() {
        let evaluation = MatchedEvaluation::new("ollama/qwen", "task", Vec::new(), "clean");
        for arm in EvaluationArm::ALL {
            assert_eq!(
                evaluation.route_request(arm).use_decision_rerank,
                arm == EvaluationArm::D
            );
        }
        assert!(!crate::routing::RouteRequest::new("task").use_decision_rerank);
    }
}
