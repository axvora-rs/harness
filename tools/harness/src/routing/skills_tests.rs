#![allow(clippy::expect_used)]

use std::collections::BTreeSet;

use super::{SkillRecord, SkillRejectCode, SkillSelectionRequest, resolve_skills};
use crate::routing::{
    AllowList, ApprovalState, FederatedCatalog, Provenance, ResourceDescriptor, ResourceKind,
    Scope, StaticSource, TrustLevel,
};

fn record(name: &str, capabilities: &[&str], apppproval: ApprovalState) -> SkillRecord {
    let id = format!("skill:{name}").parse().expect("id");
    let descriptor = ResourceDescriptor::new(id, name, Provenance::default())
        .with_summary(format!("{name} guidance"))
        .with_capabilities(capabilities.iter().map(|c| (*c).to_owned()))
        .with_cost(100);
    SkillRecord {
        descriptor,
        path: format!(".agents/skills/{name}/SKILL.md"),
        approval: apppproval,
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

fn catalog(records: &[SkillRecord]) -> FederatedCatalog {
    let mut catalog = FederatedCatalog::new();
    let descriptors = records.iter().map(|r| r.descriptor.clone()).collect();
    catalog
        .register(&StaticSource::new("project", descriptors))
        .expect("catalog");
    catalog
}

#[test]
fn unapproved_untrusted_and_unauthorized_skills_are_rejected() {
    let mut pending = record("pending", &["tenancy"], ApprovalState::Pending);
    pending.trust = TrustLevel::Approved;
    let records = vec![
        record("tenancy", &["tenancy"], ApprovalState::Approved),
        record("secret", &["secret"], ApprovalState::Approved),
        pending,
    ];
    let catalog = catalog(&records);
    let allow = AllowList::new()
        .allow("skill:tenancy")
        .allow("skill:pending");
    let mut request = SkillSelectionRequest::new("tenancy");
    let empty = BTreeSet::new();
    request.capabilities = &empty;
    let selection = resolve_skills(&records, &catalog, &request, &allow);
    assert_eq!(selection.selected.len(), 1);
    assert_eq!(selection.selected[0].as_str(), "skill:tenancy");
    assert!(
        selection
            .rejected
            .iter()
            .any(|r| r.code == SkillRejectCode::Unauthorized)
    );
    assert!(
        selection
            .rejected
            .iter()
            .any(|r| r.code == SkillRejectCode::ApprovalPending)
    );
}

#[test]
fn dependency_cycles_are_rejected_and_paths_are_not_read() {
    let mut a = record("a", &["a"], ApprovalState::Approved);
    let mut b = record("b", &["a"], ApprovalState::Approved);
    a.dependencies.insert("skill:b".parse().expect("id"));
    b.dependencies.insert("skill:a".parse().expect("id"));
    let records = vec![a, b];
    let catalog = catalog(&records);
    let allow = AllowList::new().allow("skill:*");
    let explicit = vec!["skill:a".parse().expect("id")];
    let mut request = SkillSelectionRequest::new("cycle");
    request.explicit = &explicit;
    let selection = resolve_skills(&records, &catalog, &request, &allow);
    assert!(selection.selected.is_empty());
    assert!(
        selection
            .rejected
            .iter()
            .any(|r| r.code == SkillRejectCode::DependencyCycle)
    );
    assert!(selection.load_paths.is_empty());
}

#[test]
fn token_budget_bounds_activation() {
    let mut expensive = record("expensive", &["x"], ApprovalState::Approved);
    expensive.descriptor.cost_tokens = 5_000;
    let records = vec![expensive];
    let catalog = catalog(&records);
    let allow = AllowList::new().allow("skill:*");
    let explicit = vec!["skill:expensive".parse().expect("id")];
    let mut request = SkillSelectionRequest::new("expensive");
    request.explicit = &explicit;
    let selection = resolve_skills(&records, &catalog, &request, &allow);
    assert!(selection.activated.is_empty());
    assert!(
        selection
            .rejected
            .iter()
            .any(|r| r.code == SkillRejectCode::BudgetExceeded)
    );
}

#[test]
fn descriptor_kind_is_skill() {
    let record = record("a", &[], ApprovalState::Approved);
    assert_eq!(record.descriptor.id.kind(), Some(ResourceKind::Skill));
    assert_eq!(record.descriptor.provenance.scope, Scope::External);
}
