//! Per-candidate hard checks and scoring.

use super::*;

pub(super) fn evaluate(
    registry: &AgentRegistry,
    request: &RouteRequest,
    rule: Option<&crate::model::RoutingRule>,
    rule_source: RuleSource,
    effective_data: DataClassification,
    id: &AgentId,
) -> CandidateEvaluation {
    let mut reasons = Vec::new();
    let mut accepted = true;
    let mut score = 0_i64;

    macro_rules! reject {
        ($code:expr, $detail:expr) => {{
            accepted = false;
            reasons.push(reason($code, $detail));
        }};
    }

    let Some(agent) = registry.agent(id) else {
        reject!(RouteReasonCode::UnknownAgent, "agent is not configured");
        return CandidateEvaluation {
            agent: id.clone(),
            score,
            accepted,
            reasons,
        };
    };
    if agent.source != InventorySource::Configured {
        reject!(
            RouteReasonCode::AgentNotConfigured,
            "discovered agent profile is inventory only"
        );
    }
    score = i64::from(agent.definition.priority) * 1000;
    if !agent.definition.enabled {
        reject!(RouteReasonCode::AgentDisabled, "agent is disabled");
    }

    let runtime_id = agent
        .definition
        .runtime
        .as_ref()
        .and_then(|runtime| RuntimeId::new(runtime.clone()).ok());
    let runtime = runtime_id.as_ref().and_then(|id| registry.runtime(id));
    let Some(runtime) = runtime else {
        reject!(
            RouteReasonCode::UnknownRuntime,
            "agent has no configured runtime"
        );
        return CandidateEvaluation {
            agent: id.clone(),
            score,
            accepted,
            reasons,
        };
    };
    if !runtime.settings.enabled {
        reject!(RouteReasonCode::RuntimeDisabled, "runtime is disabled");
    }
    if !runtime.health.is_available() {
        reject!(
            RouteReasonCode::RuntimeUnavailable,
            runtime
                .health
                .unavailable_reason()
                .map(|reason| reason.as_str())
                .unwrap_or("runtime is unavailable")
        );
    }

    let model_entry = agent
        .definition
        .model
        .as_ref()
        .and_then(|alias| ModelAlias::new(alias.clone()).ok())
        .and_then(|alias| registry.model(&alias));
    let Some(model_entry) = model_entry else {
        reject!(
            RouteReasonCode::UnknownModelAlias,
            "agent references no configured model alias"
        );
        return CandidateEvaluation {
            agent: id.clone(),
            score,
            accepted,
            reasons,
        };
    };
    score += i64::from(model_entry.definition.priority) * 10;
    let provider = model_entry.model.provider();
    let access = registry.provider_access(runtime, provider);
    match access {
        ProviderAccess::Local => {}
        ProviderAccess::External => {
            if !effective_data.external_eligible()
                || !effective_data
                    .within_external_limit(registry.routing().max_external_classification)
            {
                reject!(
                    RouteReasonCode::ExternalDataDenied,
                    format!(
                        "classification '{}' is not allowed for external provider '{}'",
                        effective_data.as_str(),
                        provider
                    )
                );
            }
        }
        ProviderAccess::Unauthorized => {
            reject!(
                RouteReasonCode::ProviderUnauthorized,
                format!("provider '{provider}' is not authorized by runtime policy")
            );
        }
    }
    if let Some(maximum) = agent.definition.max_data_classification
        && effective_data > maximum
    {
        reject!(
            RouteReasonCode::AgentDataLimitExceeded,
            format!(
                "classification '{}' exceeds the agent maximum '{}'",
                effective_data.as_str(),
                maximum.as_str()
            )
        );
    }

    let mut required: BTreeSet<Capability> = request.required.iter().copied().collect();
    if let Some(rule) = rule {
        required.extend(rule.require.iter().copied());
    }
    required.extend(agent.definition.capabilities.iter().copied());
    required.extend(model_entry.definition.capabilities.iter().copied());
    if let Err(error) = runtime
        .descriptor
        .capabilities
        .negotiate(required.iter().copied())
    {
        reject!(RouteReasonCode::CapabilityMissing, error.to_string());
    }

    let required_context = request
        .context_tokens
        .max(rule.and_then(|rule| rule.min_context_tokens))
        .unwrap_or(0);
    if required_context > 0 && model_entry.definition.context_tokens.unwrap_or(0) < required_context
    {
        reject!(
            RouteReasonCode::ContextCapacityExceeded,
            format!("context capacity does not cover {required_context} tokens")
        );
    }
    let required_output = request
        .output_tokens
        .max(rule.and_then(|rule| rule.required_output_tokens))
        .unwrap_or(0);
    if required_output > 0
        && model_entry.definition.max_output_tokens.unwrap_or(0) < required_output
    {
        reject!(
            RouteReasonCode::OutputBudgetExceeded,
            format!("output capacity does not cover {required_output} tokens")
        );
    }

    if let Some(rule) = rule {
        if let Some(minimum) = rule.min_success_rate {
            match request
                .performance
                .get(id.as_str())
                .and_then(AgentPerformance::success_rate)
            {
                None => reject!(
                    RouteReasonCode::PerformanceUnverified,
                    "no completed execution samples"
                ),
                Some(rate) if rate < minimum => reject!(
                    RouteReasonCode::PerformanceBelowThreshold,
                    format!("observed success rate {rate:.2} is below {minimum:.2}")
                ),
                Some(rate) => reasons.push(reason(
                    RouteReasonCode::PerformanceVerified,
                    format!("observed success rate {rate:.2}"),
                )),
            }
        }
        if let Some(maximum) = rule.max_average_duration_ms {
            match request
                .performance
                .get(id.as_str())
                .and_then(|performance| performance.average_duration_ms)
            {
                None => reject!(
                    RouteReasonCode::PerformanceUnverified,
                    "no observed duration samples"
                ),
                Some(average) if average > maximum => reject!(
                    RouteReasonCode::LatencyAboveThreshold,
                    format!("observed average {average} ms exceeds {maximum} ms")
                ),
                Some(average) => reasons.push(reason(
                    RouteReasonCode::PerformanceVerified,
                    format!("observed average duration {average} ms"),
                )),
            }
        }
    }

    if access == ProviderAccess::External && runtime.models_observed {
        if runtime
            .models
            .iter()
            .any(|model| model.model == model_entry.model)
        {
            // Exact model was observed; nothing to report.
        } else {
            reject!(
                RouteReasonCode::ModelNotReported,
                format!(
                    "model '{}' is not in the runtime's observed inventory",
                    model_entry.model
                )
            );
        }
    } else if access == ProviderAccess::External && !runtime.models_observed {
        reasons.push(reason(
            RouteReasonCode::ModelInventoryUnavailable,
            "runtime model discovery is unavailable; explicit registration is used",
        ));
    }

    if let Some(rule) = rule
        && rule.deny.iter().any(|denied| denied == id.as_str())
    {
        reject!(
            RouteReasonCode::DeniedByRule,
            "agent is denied by the selected routing rule"
        );
    }

    if let Some(rule) = rule
        && rule.prefer.iter().any(|preferred| preferred == id.as_str())
    {
        score += 100;
        reasons.push(reason(
            RouteReasonCode::PreferredByRule,
            "rule prefers this agent",
        ));
    }
    if request.explicit_agent.is_some() {
        score += 10_000;
        reasons.push(reason(
            RouteReasonCode::ExplicitAgent,
            "explicitly requested; policy checks still apply",
        ));
    }
    if rule.is_none() && registry.routing().default_agent.as_deref() == Some(id.as_str()) {
        score += 50;
        reasons.push(reason(
            RouteReasonCode::DefaultAgent,
            "configured default agent",
        ));
    }
    if rule_source == RuleSource::AdvisoryHint {
        reasons.push(reason(
            RouteReasonCode::AdvisoryClassification,
            "rule came from an advisory hint",
        ));
    }
    if accepted {
        reasons.push(reason(RouteReasonCode::Eligible, "all hard checks passed"));
    }

    CandidateEvaluation {
        agent: id.clone(),
        score,
        accepted,
        reasons,
    }
}
