mod support;

use std::{collections::BTreeMap, path::Path};

use axvora_harness::{
    agents::{
        AgentPerformance, AgentRegistry, AgentRuntime, DataClassification, DiscoverySupport,
        ExecutionPlan, ExecutionRequest, ModelAlias, RouteReasonCode, RouteRequest,
        RunningExecution, RuntimeDescriptor, RuntimeError, RuntimeHealth, RuntimeId, resolve,
    },
    contracts::{Capability, CapabilityManifest, CapabilityNegotiationError},
};

fn registry(config: &str, discovery: axvora_harness::agents::DiscoveryReport) -> AgentRegistry {
    AgentRegistry::from_parts(Path::new("."), support::config(config), discovery)
}

fn has_reason(decision: &axvora_harness::agents::RouteDecision, code: RouteReasonCode) -> bool {
    decision
        .candidates
        .iter()
        .flat_map(|candidate| candidate.reasons.iter())
        .chain(decision.notes.iter())
        .any(|reason| reason.code == code)
}

#[test]
fn models_and_agents_register_without_source_changes() {
    for (model, agent) in [("first", "builder"), ("second", "reviewer")] {
        let config = format!(
            r#"
[runtimes.opencode]
kind = "opencode"
local_providers = ["ollama"]

[models.{model}]
model = "ollama/test:1b"

[agents.{agent}]
runtime = "opencode"
model = "{model}"
"#
        );
        let registry = registry(&config, support::discovery_with("opencode", &[], &[]));
        assert!(registry.is_valid(), "config-only registration is valid");
        assert!(
            registry
                .model(&ModelAlias::new(model).unwrap_or_else(|error| panic!("{error}")))
                .is_some()
        );
        assert!(
            registry
                .agent(
                    &axvora_harness::agents::AgentId::new(agent)
                        .unwrap_or_else(|error| panic!("{error}"))
                )
                .is_some()
        );
    }
}

#[test]
fn discovered_inventory_never_authorizes_execution() {
    let config = r#"
[runtimes.opencode]
kind = "opencode"
local_providers = ["ollama"]
"#;
    let registry = registry(
        config,
        support::discovery_with("opencode", &["opencode/foo"], &["reviewer"]),
    );
    let decision = resolve(
        &registry,
        &RouteRequest {
            explicit_agent: Some("reviewer".to_owned()),
            data_classification: DataClassification::Public,
            ..RouteRequest::default()
        },
    );
    assert!(decision.selected.is_none());
    assert!(has_reason(&decision, RouteReasonCode::AgentNotConfigured));
    assert!(
        registry
            .model(&ModelAlias::new("foo").unwrap_or_else(|error| panic!("{error}")))
            .is_none(),
        "discovered models are inventory, not trusted aliases"
    );
}

#[test]
fn unsupported_capabilities_fail_explicitly() {
    let config = r#"
[runtimes.opencode]
kind = "opencode"
local_providers = ["ollama"]

[models.local]
model = "ollama/test:1b"

[agents.builder]
runtime = "opencode"
model = "local"
capabilities = ["streaming"]
"#;
    let registry = registry(config, support::discovery_with("opencode", &[], &[]));
    let decision = resolve(
        &registry,
        &RouteRequest {
            data_classification: DataClassification::Public,
            ..RouteRequest::default()
        },
    );
    assert!(decision.selected.is_none());
    assert!(has_reason(&decision, RouteReasonCode::CapabilityMissing));
}

#[test]
fn configuration_precedence_is_deterministic() {
    let config = r#"
[runtimes.opencode]
kind = "opencode"
binary = "/configured/opencode"
local_providers = ["ollama"]

[models.local]
model = "ollama/test:1b"

[agents.reviewer]
runtime = "opencode"
model = "local"
enabled = true
priority = 9
"#;
    let registry = registry(
        config,
        support::discovery_with("opencode", &["opencode/foo"], &["reviewer"]),
    );
    let runtime = registry
        .runtimes()
        .next()
        .unwrap_or_else(|| panic!("runtime"));
    assert_eq!(
        runtime.binary,
        std::path::PathBuf::from("/configured/opencode")
    );
    let agent = registry
        .agent(
            &axvora_harness::agents::AgentId::new("reviewer")
                .unwrap_or_else(|error| panic!("{error}")),
        )
        .unwrap_or_else(|| panic!("agent"));
    assert_eq!(
        agent.source,
        axvora_harness::agents::InventorySource::Configured
    );
    assert!(agent.definition.enabled);
    assert_eq!(agent.definition.priority, 9);
}

#[test]
fn unauthorized_provider_is_rejected_before_execution() {
    let config = r#"
[runtimes.opencode]
kind = "opencode"
local_providers = ["ollama"]

[models.foreign]
model = "opencode/some-model"

[agents.builder]
runtime = "opencode"
model = "foreign"
"#;
    let registry = registry(config, support::discovery_with("opencode", &[], &[]));
    let decision = resolve(
        &registry,
        &RouteRequest {
            data_classification: DataClassification::Public,
            ..RouteRequest::default()
        },
    );
    assert!(decision.selected.is_none());
    assert!(has_reason(&decision, RouteReasonCode::ProviderUnauthorized));
}

#[test]
fn private_tasks_never_route_to_external_providers() {
    let config = r#"
[runtimes.opencode]
kind = "opencode"
external_providers = ["opencode"]

[models.remote]
model = "opencode/some-model"

[agents.remote]
runtime = "opencode"
model = "remote"

[routing]
max_external_classification = "restricted"
"#;
    let registry = registry(
        config,
        support::discovery_with("opencode", &["opencode/some-model"], &[]),
    );
    for classification in [
        DataClassification::Confidential,
        DataClassification::Restricted,
    ] {
        let decision = resolve(
            &registry,
            &RouteRequest {
                data_classification: classification,
                ..RouteRequest::default()
            },
        );
        assert!(
            decision.selected.is_none(),
            "{classification:?} must never select an external provider"
        );
        assert!(has_reason(&decision, RouteReasonCode::ExternalDataDenied));
    }
    let public = resolve(
        &registry,
        &RouteRequest {
            data_classification: DataClassification::Public,
            ..RouteRequest::default()
        },
    );
    assert!(public.selected.is_some());
}

#[test]
fn unknown_model_alias_does_not_fall_back_silently() {
    let base = r#"
[runtimes.opencode]
kind = "opencode"
local_providers = ["ollama"]

[models.local]
model = "ollama/test:1b"

[agents.preferred]
runtime = "opencode"
model = "missing-alias"
priority = 100

[agents.fallback]
runtime = "opencode"
model = "local"
priority = 1
"#;
    let strict = registry(
        &format!("{base}\n[routing]\nallow_fallback = false\n"),
        support::discovery_with("opencode", &[], &[]),
    );
    let decision = resolve(
        &strict,
        &RouteRequest {
            data_classification: DataClassification::Public,
            ..RouteRequest::default()
        },
    );
    assert!(decision.selected.is_none());
    assert!(decision.fallback_suppressed);
    assert!(has_reason(&decision, RouteReasonCode::UnknownModelAlias));

    let permissive = registry(
        &format!("{base}\n[routing]\nallow_fallback = true\n"),
        support::discovery_with("opencode", &[], &[]),
    );
    let decision = resolve(
        &permissive,
        &RouteRequest {
            data_classification: DataClassification::Public,
            ..RouteRequest::default()
        },
    );
    assert_eq!(
        decision.selected.map(|agent| agent.to_string()).as_deref(),
        Some("fallback")
    );
}

#[test]
fn advisory_classification_cannot_override_trusted_policy() {
    let config = r#"
[runtimes.opencode]
kind = "opencode"
external_providers = ["opencode"]

[models.remote]
model = "opencode/some-model"

[agents.remote]
runtime = "opencode"
model = "remote"

[routing]
max_external_classification = "public"

[routing.rules.review]
prefer = ["remote"]
data_classification = "public"
"#;
    let registry = registry(
        config,
        support::discovery_with("opencode", &["opencode/some-model"], &[]),
    );
    let decision = resolve(
        &registry,
        &RouteRequest {
            classification_hint: Some("review".to_owned()),
            data_classification: DataClassification::Confidential,
            ..RouteRequest::default()
        },
    );
    assert!(decision.selected.is_none());
    assert_eq!(decision.rule.as_deref(), Some("review"));
    assert!(has_reason(&decision, RouteReasonCode::ExternalDataDenied));
}

struct MockRuntime {
    descriptor: RuntimeDescriptor,
}

impl AgentRuntime for MockRuntime {
    fn descriptor(&self) -> RuntimeDescriptor {
        self.descriptor.clone()
    }

    fn health(&self) -> RuntimeHealth {
        RuntimeHealth::Available { version: None }
    }

    fn plan(&self, _request: &ExecutionRequest) -> Result<ExecutionPlan, RuntimeError> {
        Err(RuntimeError::InvalidRequest("mock runtime".to_owned()))
    }

    fn launch(
        &self,
        _request: ExecutionRequest,
    ) -> Result<Box<dyn RunningExecution>, RuntimeError> {
        Err(RuntimeError::InvalidRequest("mock runtime".to_owned()))
    }
}

fn negotiate(
    runtime: &dyn AgentRuntime,
    required: &[Capability],
) -> Result<(), CapabilityNegotiationError> {
    runtime
        .descriptor()
        .capabilities
        .negotiate(required.iter().copied())
}

#[test]
fn runtime_adapters_are_interchangeable_where_capabilities_match() {
    let manifest =
        CapabilityManifest::new([Capability::Cancellation, Capability::StructuredEvents]);
    let make = |id: &str, manifest: CapabilityManifest| MockRuntime {
        descriptor: RuntimeDescriptor {
            id: RuntimeId::new(id).unwrap_or_else(|error| panic!("{error}")),
            kind: "mock".to_owned(),
            capabilities: manifest,
            discovery: DiscoverySupport::default(),
        },
    };
    let first: &dyn AgentRuntime = &make("first", manifest.clone());
    let second: &dyn AgentRuntime = &make("second", manifest);
    let limited: &dyn AgentRuntime = &make(
        "limited",
        CapabilityManifest::new([Capability::Cancellation]),
    );

    assert!(negotiate(first, &[Capability::StructuredEvents]).is_ok());
    assert_eq!(
        negotiate(first, &[Capability::StructuredEvents]),
        negotiate(second, &[Capability::StructuredEvents])
    );
    assert!(negotiate(limited, &[Capability::StructuredEvents]).is_err());
}

#[test]
fn verified_performance_is_required_when_a_rule_asks_for_it() {
    let config = r#"
[runtimes.opencode]
kind = "opencode"
local_providers = ["ollama"]

[models.local]
model = "ollama/test:1b"

[agents.builder]
runtime = "opencode"
model = "local"

[routing.rules.review]
min_success_rate = 0.9
max_average_duration_ms = 200
"#;
    let registry = registry(config, support::discovery_with("opencode", &[], &[]));
    let route = |performance: BTreeMap<String, AgentPerformance>| {
        resolve(
            &registry,
            &RouteRequest {
                task_kind: Some("review".to_owned()),
                data_classification: DataClassification::Public,
                performance,
                ..RouteRequest::default()
            },
        )
    };

    let unmeasured = route(BTreeMap::new());
    assert!(unmeasured.selected.is_none());
    assert!(has_reason(
        &unmeasured,
        RouteReasonCode::PerformanceUnverified
    ));

    let poor = route(BTreeMap::from([(
        "builder".to_owned(),
        AgentPerformance {
            attempts: 10,
            successes: 5,
            average_duration_ms: Some(100),
        },
    )]));
    assert!(poor.selected.is_none());
    assert!(has_reason(
        &poor,
        RouteReasonCode::PerformanceBelowThreshold
    ));

    let slow = route(BTreeMap::from([(
        "builder".to_owned(),
        AgentPerformance {
            attempts: 10,
            successes: 9,
            average_duration_ms: Some(250),
        },
    )]));
    assert!(slow.selected.is_none());
    assert!(has_reason(&slow, RouteReasonCode::LatencyAboveThreshold));

    let good = route(BTreeMap::from([(
        "builder".to_owned(),
        AgentPerformance {
            attempts: 10,
            successes: 9,
            average_duration_ms: Some(100),
        },
    )]));
    assert!(good.selected.is_some());
    assert!(has_reason(&good, RouteReasonCode::PerformanceVerified));
}
