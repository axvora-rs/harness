//! Routing-to-scope regression tests for task-scoped runtime isolation.

#![allow(clippy::expect_used)]

use std::path::Path;
use std::process::Command;

use super::*;
use crate::opencode::environment::{HostEnvironment, configure_environment};
use crate::routing::{
    ApprovalState, FederatedCatalog, Provenance, ResourceDescriptor, ResourceId, ResourceKind,
    RouteOutcome, RouteStage, RouteStats, SkillRecord, StaticSource, TrustLevel,
};

#[test]
fn declared_external_provider_is_rendered_without_credentials() {
    let temp = tempfile::tempdir().expect("tempdir");
    let scope = TaskScope::new().with_provider(ProviderEntry {
        name: "acme".to_owned(),
        base_url: Some("https://api.example.test".to_owned()),
        models: ["model-1".to_owned()].into_iter().collect(),
    });
    let config = OpenCodeConfig::default()
        .with_binary("/bin/true")
        .with_project_root(temp.path())
        .with_model("acme/model-1")
        .with_data_policy(OpenCodeDataPolicy::ExternalAuthorized)
        .with_external_provider("acme")
        .with_scope(scope);
    let mut command = Command::new("/bin/true");
    let directory = configure_environment(&mut command, &config, &HostEnvironment::empty())
        .expect("scoped environment");
    let document: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(directory.join("opencode.json")).expect("document"),
    )
    .expect("json");
    assert_eq!(
        document["providers"]["acme"]["settings"]["baseURL"],
        "https://api.example.test"
    );
    assert_eq!(
        document["providers"]["acme"]["models"]["model-1"]["name"],
        "model-1"
    );
    assert!(document["providers"]["acme"].get("apiKey").is_none());

    let _ = std::fs::remove_dir_all(directory);
}

#[test]
fn scope_bounds_reject_relative_paths_and_unknown_tools() {
    assert!(matches!(
        TaskScope::new()
            .with_instruction_path(Path::new("relative.md"))
            .validate(),
        Err(OpenCodeError::InvalidConfig)
    ));
    assert!(matches!(
        TaskScope::new()
            .with_mcp_tool("github", "create_issue")
            .validate(),
        Err(OpenCodeError::InvalidConfig)
    ));
    assert!(matches!(
        TaskScope::new()
            .with_mcp_server(
                "github",
                McpServerEntry::Remote {
                    url: "http://example.test/mcp".to_owned()
                }
            )
            .validate(),
        Err(OpenCodeError::InvalidConfig)
    ));
    assert!(matches!(
        TaskScope::new()
            .with_native_tools((0..=MAX_NATIVE_TOOLS).map(|index| format!("tool{index}")))
            .validate(),
        Err(OpenCodeError::InvalidConfig)
    ));
}

fn skill_record(root: &Path, name: &str) -> SkillRecord {
    let id = ResourceId::new(ResourceKind::Skill, name).expect("id");
    SkillRecord {
        descriptor: ResourceDescriptor::new(id, name, Provenance::default())
            .with_summary(format!("{name} guidance"))
            .with_cost(10),
        path: root
            .join(name)
            .join("SKILL.md")
            .to_string_lossy()
            .into_owned(),
        approval: ApprovalState::Approved,
        trust: TrustLevel::Reviewed,
        since: None,
        until: None,
        version_bound_invalid: false,
        dependencies: Default::default(),
        required_tools: Default::default(),
        effectiveness: None,
        baseline: false,
    }
}

#[test]
fn routed_bundle_becomes_a_bounded_scope_and_missing_sources_fail_closed() {
    let temp = tempfile::tempdir().expect("tempdir");
    let skill = skill_record(temp.path(), "tenancy");
    let mut catalog = FederatedCatalog::new();
    catalog
        .register(&StaticSource::new(
            "project",
            vec![skill.descriptor.clone()],
        ))
        .expect("catalog");
    let mut sources = ScopeSources::new(temp.path()).with_skill(skill.clone());
    sources = sources.with_mcp_server(
        "github",
        McpServerEntry::Remote {
            url: "https://mcp.example.test/github".to_owned(),
        },
    );

    let mut bundle = crate::routing::TaskCapabilityBundle::new("tenant audit");
    bundle.skills.push(skill.descriptor.id.clone());
    bundle
        .mandatory_instructions
        .push("never weaken a gate".to_owned());
    bundle
        .mcp_servers
        .push(ResourceId::new(ResourceKind::McpServer, "github").expect("server"));
    bundle
        .mcp_tools
        .push(ResourceId::new(ResourceKind::McpTool, "github/create_issue").expect("tool"));
    let mut outcome = RouteOutcome {
        stage: RouteStage::Bundle,
        short_circuited: true,
        selected: vec![
            skill.descriptor.id.clone(),
            ResourceId::new(ResourceKind::Plugin, "acme.plugin").expect("plugin"),
        ],
        bundle,
        reasons: Vec::new(),
        rejected: Vec::new(),
        stats: RouteStats::default(),
    };

    let scope = scope_from_route(&outcome, &sources).expect("scope");
    let exposure = scope.exposure();
    assert_eq!(exposure.skills, vec!["tenancy".to_owned()]);
    assert_eq!(exposure.mcp_servers, vec!["github".to_owned()]);
    assert_eq!(exposure.plugins, vec!["acme.plugin".to_owned()]);
    assert_eq!(exposure.instructions, 1);

    outcome
        .bundle
        .mcp_servers
        .push(ResourceId::new(ResourceKind::McpServer, "sentry").expect("server"));
    assert!(matches!(
        scope_from_route(&outcome, &sources),
        Err(OpenCodeError::MissingCapabilitySource(_))
    ));
}
