use super::*;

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
