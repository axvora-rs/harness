//! Deterministic, explainable agent selection.
//!
//! Every candidate is evaluated against the same hard checks and every
//! acceptance or rejection carries a machine-readable reason. A model-assisted
//! classification can only *recommend* a rule; it never bypasses a check.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::{contracts::Capability, model::DataClassification};

use super::{
    descriptor::InventorySource,
    ids::{AgentId, ModelAlias, RuntimeId},
    registry::{AgentRegistry, ProviderAccess},
};

/// Why a candidate was accepted or rejected.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteReasonCode {
    Eligible,
    Selected,
    ExplicitAgent,
    DefaultAgent,
    PreferredByRule,
    AdvisoryClassification,
    DeniedByRule,
    AgentNotConfigured,
    AgentDisabled,
    UnknownAgent,
    UnknownRuntime,
    RuntimeDisabled,
    RuntimeUnavailable,
    UnknownModelAlias,
    ModelNotReported,
    ModelInventoryUnavailable,
    CapabilityMissing,
    ProviderUnauthorized,
    ExternalDataDenied,
    AgentDataLimitExceeded,
    ContextCapacityExceeded,
    OutputBudgetExceeded,
    PerformanceUnverified,
    PerformanceBelowThreshold,
    LatencyAboveThreshold,
    PerformanceVerified,
    FallbackSuppressed,
    NoEligibleCandidate,
}

/// One explanation attached to a candidate or to the decision.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct RouteReason {
    pub code: RouteReasonCode,
    pub detail: String,
}

fn reason(code: RouteReasonCode, detail: impl Into<String>) -> RouteReason {
    RouteReason {
        code,
        detail: detail.into(),
    }
}

/// Which input selected the routing rule.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleSource {
    #[default]
    None,
    TaskKind,
    AdvisoryHint,
}

/// Verified performance observed for one agent in execution records.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
pub struct AgentPerformance {
    pub attempts: u64,
    pub successes: u64,
    pub average_duration_ms: Option<u64>,
}

impl AgentPerformance {
    /// Observed success rate, or `None` when there are no completed samples.
    pub fn success_rate(&self) -> Option<f64> {
        (self.attempts > 0).then_some(self.successes as f64 / self.attempts as f64)
    }
}

/// Inputs to deterministic routing.
#[derive(Clone, Debug)]
pub struct RouteRequest {
    pub task_kind: Option<String>,
    /// Optional model-assisted recommendation. Advisory only.
    pub classification_hint: Option<String>,
    pub required: BTreeSet<Capability>,
    pub data_classification: DataClassification,
    pub context_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub explicit_agent: Option<String>,
    /// Measured performance keyed by agent id. Empty means unmeasured.
    pub performance: BTreeMap<String, AgentPerformance>,
}

impl Default for RouteRequest {
    fn default() -> Self {
        Self {
            task_kind: None,
            classification_hint: None,
            required: BTreeSet::new(),
            data_classification: DataClassification::Restricted,
            context_tokens: None,
            output_tokens: None,
            explicit_agent: None,
            performance: BTreeMap::new(),
        }
    }
}

/// Evaluation of one candidate.
#[derive(Clone, Debug, Serialize)]
pub struct CandidateEvaluation {
    pub agent: AgentId,
    pub score: i64,
    pub accepted: bool,
    pub reasons: Vec<RouteReason>,
}

/// Complete routing result, including rejected candidates.
#[derive(Clone, Debug, Serialize)]
pub struct RouteDecision {
    pub selected: Option<AgentId>,
    pub rule: Option<String>,
    pub rule_source: RuleSource,
    pub fallback_suppressed: bool,
    pub candidates: Vec<CandidateEvaluation>,
    pub notes: Vec<RouteReason>,
}

impl RouteDecision {
    /// One-line explanation for human output.
    pub fn summary(&self) -> String {
        match &self.selected {
            Some(agent) => format!("selected agent '{agent}'"),
            None => "no eligible agent".to_owned(),
        }
    }
}

/// Resolve the best eligible agent or explain why none was selected.
pub fn resolve(registry: &AgentRegistry, request: &RouteRequest) -> RouteDecision {
    let (rule_name, rule, rule_source) = select_rule(registry, request);
    let mut effective_data = request.data_classification;
    if let Some(minimum) = rule.as_ref().and_then(|rule| rule.data_classification) {
        effective_data = effective_data.max(minimum);
    }

    let mut notes = Vec::new();
    if rule_source == RuleSource::AdvisoryHint {
        notes.push(reason(
            RouteReasonCode::AdvisoryClassification,
            "advisory hint selected the rule; deterministic checks still authorize",
        ));
    }

    let ids: Vec<AgentId> = match &request.explicit_agent {
        Some(raw) => match AgentId::new(raw.clone()) {
            Ok(id) => vec![id],
            Err(error) => {
                notes.push(reason(
                    RouteReasonCode::UnknownAgent,
                    format!("explicit agent is invalid: {error}"),
                ));
                Vec::new()
            }
        },
        None => registry
            .agents()
            .filter(|agent| agent.source == InventorySource::Configured)
            .map(|agent| agent.id.clone())
            .collect(),
    };

    let mut candidates: Vec<CandidateEvaluation> = ids
        .iter()
        .map(|id| {
            evaluate(
                registry,
                request,
                rule.as_ref(),
                rule_source,
                effective_data,
                id,
            )
        })
        .collect();
    candidates.sort_by(|left, right| {
        right
            .score
            .cmp(&left.score)
            .then_with(|| left.agent.cmp(&right.agent))
    });

    let explicit = request.explicit_agent.is_some();
    let mut fallback_suppressed = false;
    let selected = if explicit {
        candidates
            .iter()
            .find(|candidate| candidate.accepted)
            .map(|candidate| candidate.agent.clone())
    } else {
        let top_overall = candidates.first();
        let top_accepted = candidates.iter().find(|candidate| candidate.accepted);
        match top_accepted {
            Some(candidate) => {
                let suppressed = !registry.routing().allow_fallback
                    && top_overall.is_some_and(|top| !top.accepted && top.score > candidate.score);
                if suppressed {
                    fallback_suppressed = true;
                    notes.push(reason(
                        RouteReasonCode::FallbackSuppressed,
                        format!(
                            "higher-scored candidate '{}' was rejected and fallback is disabled",
                            top_overall
                                .map(|top| top.agent.to_string())
                                .unwrap_or_default()
                        ),
                    ));
                    None
                } else {
                    Some(candidate.agent.clone())
                }
            }
            None => None,
        }
    };

    if let Some(selected) = &selected
        && let Some(candidate) = candidates
            .iter_mut()
            .find(|candidate| &candidate.agent == selected)
    {
        candidate
            .reasons
            .push(reason(RouteReasonCode::Selected, "highest eligible score"));
    }
    if selected.is_none() && notes.is_empty() {
        notes.push(reason(
            RouteReasonCode::NoEligibleCandidate,
            "every candidate failed a hard check",
        ));
    }

    RouteDecision {
        selected,
        rule: rule_name,
        rule_source,
        fallback_suppressed,
        candidates,
        notes,
    }
}

fn select_rule(
    registry: &AgentRegistry,
    request: &RouteRequest,
) -> (
    Option<String>,
    Option<crate::model::RoutingRule>,
    RuleSource,
) {
    if let Some(kind) = &request.task_kind {
        return match registry.routing().rules.get(kind) {
            Some(rule) => (Some(kind.clone()), Some(rule.clone()), RuleSource::TaskKind),
            None => (None, None, RuleSource::None),
        };
    }
    if let Some(hint) = &request.classification_hint
        && let Some(rule) = registry.routing().rules.get(hint)
    {
        return (
            Some(hint.clone()),
            Some(rule.clone()),
            RuleSource::AdvisoryHint,
        );
    }
    (None, None, RuleSource::None)
}

mod evaluate;

use evaluate::evaluate;
