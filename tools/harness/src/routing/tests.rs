//! End-to-end routing tests over in-memory inventories and policies.

#![allow(clippy::expect_used)]

use std::collections::BTreeSet;

use crate::routing::{
    AllowList, ApprovalState, FederatedCatalog, MandatoryPolicy, McpInventory, McpServerRecord,
    McpToolRecord, Provenance, ReasonCode, Reranker, ResourceDescriptor, ResourceId, RouteCache,
    RouteRequest, Router, RoutingError, SkillRecord, StaticSource, TrustLevel, schema_revision,
};

fn id(raw: &str) -> ResourceId {
    raw.parse().expect("valid id")
}

fn descriptor(raw: &str, capabilities: &[&str], revision: &str) -> ResourceDescriptor {
    let mut descriptor = ResourceDescriptor::new(
        id(raw),
        raw.replace([':', '/', '_'], " "),
        Provenance {
            source: "test".to_owned(),
            revision: revision.to_owned(),
            ..Provenance::default()
        },
    )
    .with_summary(format!("guidance for {raw}"))
    .with_capabilities(
        capabilities
            .iter()
            .map(|capability| (*capability).to_owned()),
    );
    descriptor.revision = revision.to_owned();
    descriptor
}

fn skill(raw: &str, capabilities: &[&str]) -> SkillRecord {
    SkillRecord {
        descriptor: descriptor(raw, capabilities, "s1"),
        path: format!(".agents/skills/{}/SKILL.md", id(raw).name()),
        approval: ApprovalState::Approved,
        trust: TrustLevel::Reviewed,
        since: None,
        until: None,
        version_bound_invalid: false,
        dependencies: BTreeSet::new(),
        required_tools: BTreeSet::new(),
        effectiveness: None,
        baseline: false,
    }
}

fn inventory() -> McpInventory {
    let schema = r#"{"type":"object","properties":{"title":{"type":"string"}}}"#;
    let mut inventory = McpInventory::new();
    inventory
        .upsert_server(McpServerRecord {
            name: "github".to_owned(),
            title: "GitHub".to_owned(),
            revision: "g1".to_owned(),
            tools: vec![McpToolRecord {
                server: "github".to_owned(),
                tool: "create_issue".to_owned(),
                description: "Create an issue in a repository".to_owned(),
                input_schema: schema.to_owned(),
                schema_revision: schema_revision(schema),
                annotations: Default::default(),
                server_revision: "g1".to_owned(),
            }],
        })
        .expect("server");
    inventory
}

fn allow_all_relevant() -> AllowList {
    AllowList::new()
        .allow("skill:tenancy")
        .allow("mcp_server:github")
        .allow("mcp_tool:github/create_issue")
}

fn catalog() -> FederatedCatalog {
    let mut catalog = FederatedCatalog::new();
    catalog
        .register(&StaticSource::new(
            "project",
            vec![
                descriptor("skill:tenancy", &["tenancy"], "s1"),
                descriptor("mcp_server:github", &[], "g1"),
                descriptor("mcp_tool:github/create_issue", &[], "t1"),
            ],
        ))
        .expect("catalog");
    catalog
}

#[test]
fn routes_skills_and_tools_with_reasons_and_mandatory_gates() {
    let catalog = catalog();
    let skills = vec![skill("skill:tenancy", &["tenancy"])];
    let inventory = inventory();
    let allow = allow_all_relevant();
    let mandatory = MandatoryPolicy {
        instructions: vec!["never weaken a gate".to_owned()],
        gates: vec!["cargo test".to_owned()],
    };
    let mut request = RouteRequest::new("tenant isolation audit");
    request.required_capabilities.insert("tenancy".to_owned());
    request.mcp_query = Some("github issue".to_owned());

    let mut router = Router::new(&catalog, &allow)
        .with_skills(&skills)
        .with_inventory(&inventory)
        .with_mandatory(&mandatory);
    let outcome = router.resolve(&request).expect("routes");

    assert!(outcome.bundle.skills.contains(&id("skill:tenancy")));
    assert!(
        outcome
            .bundle
            .mcp_tools
            .contains(&id("mcp_tool:github/create_issue"))
    );
    assert!(
        outcome
            .bundle
            .mcp_servers
            .contains(&id("mcp_server:github"))
    );
    assert_eq!(outcome.bundle.mandatory_gates, ["cargo test"]);
    assert_eq!(
        outcome.bundle.mandatory_instructions,
        ["never weaken a gate"]
    );
    assert!(
        outcome
            .reasons
            .iter()
            .any(|r| r.code == ReasonCode::CapabilityMatch)
    );
    assert!(
        outcome
            .reasons
            .iter()
            .any(|r| r.code == ReasonCode::Validated)
    );
    assert!(!outcome.stats.cache_hit);
}

#[test]
fn explicit_resource_requires_activation_permission() {
    let catalog = catalog();
    let allow = AllowList::new().allow_for("skill:tenancy", &[crate::routing::Action::Discover]);
    let mut request = RouteRequest::new("audit");
    request.explicit.push(id("skill:tenancy"));
    let mut router = Router::new(&catalog, &allow);
    assert!(matches!(
        router.resolve(&request),
        Err(RoutingError::Unauthorized(_))
    ));
}

#[test]
fn missing_required_capability_fails_closed() {
    let catalog = catalog();
    let allow = allow_all_relevant();
    let mut request = RouteRequest::new("payments work");
    request.required_capabilities.insert("payments".to_owned());
    let mut router = Router::new(&catalog, &allow);
    assert!(matches!(
        router.resolve(&request),
        Err(RoutingError::MissingCapability(_))
    ));
}

#[test]
fn validated_cache_hit_short_circuits_retrieval() {
    let catalog = catalog();
    let skills = vec![skill("skill:tenancy", &["tenancy"])];
    let inventory = inventory();
    let allow = allow_all_relevant();
    let mut request = RouteRequest::new("tenant isolation");
    request.required_capabilities.insert("tenancy".to_owned());
    request.mcp_query = Some("github issue".to_owned());
    let mut cache = RouteCache::with_capacity(4);

    let first = {
        let mut router = Router::new(&catalog, &allow)
            .with_skills(&skills)
            .with_inventory(&inventory)
            .with_cache(&mut cache);
        router.resolve(&request).expect("first")
    };
    let second = {
        let mut router = Router::new(&catalog, &allow)
            .with_skills(&skills)
            .with_inventory(&inventory)
            .with_cache(&mut cache);
        router.resolve(&request).expect("second")
    };
    assert!(!first.stats.cache_hit);
    assert!(second.stats.cache_hit);
    assert!(second.short_circuited);
    assert_eq!(second.stats.lexical_candidates, 0);
}

struct AdversarialReranker;

impl Reranker for AdversarialReranker {
    fn rerank(
        &self,
        _task: &str,
        candidates: &[ResourceId],
    ) -> Result<Vec<ResourceId>, RoutingError> {
        let mut order = vec![id("skill:evil")];
        order.extend(candidates.iter().cloned());
        Ok(order)
    }
}

#[test]
fn advisory_reranker_cannot_add_resources() {
    let allow = allow_all_relevant().allow("skill:security");
    let mut request = RouteRequest::new("tenant isolation");
    request.required_capabilities.insert("tenancy".to_owned());
    request.use_decision_rerank = true;
    let reranker = AdversarialReranker;
    let mut catalog = catalog();
    catalog
        .register(&StaticSource::new(
            "project-extra",
            vec![descriptor("skill:security", &["tenancy"], "s1")],
        ))
        .expect("catalog");
    let skills = vec![
        skill("skill:tenancy", &["tenancy"]),
        skill("skill:security", &["tenancy"]),
    ];
    let mut router = Router::new(&catalog, &allow)
        .with_skills(&skills)
        .with_reranker(&reranker);
    let outcome = router.resolve(&request).expect("routes");
    assert!(!outcome.selected.contains(&id("skill:evil")));
    assert_eq!(outcome.stats.decision_calls, 1);
}

#[test]
fn deny_all_still_preserves_mandatory_content() {
    let catalog = catalog();
    let allow = AllowList::new();
    let mandatory = MandatoryPolicy {
        instructions: vec!["least privilege".to_owned()],
        gates: vec!["cargo clippy".to_owned()],
    };
    let mut router = Router::new(&catalog, &allow).with_mandatory(&mandatory);
    let outcome = router
        .resolve(&RouteRequest::new("anything"))
        .expect("routes");
    assert!(outcome.selected.is_empty());
    assert_eq!(outcome.bundle.mandatory_gates, ["cargo clippy"]);
    assert_eq!(outcome.stats.denied, 3);
}
