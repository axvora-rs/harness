use std::collections::{BTreeMap, BTreeSet};

use crate::routing::{
    Action, ApprovalState, Authorization, FederatedCatalog, ResourceId, ResourceKind, SkillRecord,
    SkillSelectionRequest,
};

use super::SkillRejectCode;

pub(super) fn dependency_closure(
    root: &SkillRecord,
    by_id: &BTreeMap<ResourceId, &SkillRecord>,
    catalog: &FederatedCatalog,
    request: &SkillSelectionRequest<'_>,
    authorization: &dyn Authorization,
    already_active: &BTreeSet<ResourceId>,
) -> Result<Vec<ResourceId>, (SkillRejectCode, String)> {
    let mut order = Vec::new();
    let mut visited = BTreeSet::new();
    let mut stack = Vec::new();
    visit(
        &root.descriptor.id,
        by_id,
        catalog,
        request,
        authorization,
        already_active,
        &mut visited,
        &mut stack,
        &mut order,
    )?;
    Ok(order)
}

#[allow(clippy::too_many_arguments)]
fn visit(
    id: &ResourceId,
    by_id: &BTreeMap<ResourceId, &SkillRecord>,
    catalog: &FederatedCatalog,
    request: &SkillSelectionRequest<'_>,
    authorization: &dyn Authorization,
    already_active: &BTreeSet<ResourceId>,
    visited: &mut BTreeSet<ResourceId>,
    stack: &mut Vec<ResourceId>,
    order: &mut Vec<ResourceId>,
) -> Result<(), (SkillRejectCode, String)> {
    if already_active.contains(id) || visited.contains(id) {
        return Ok(());
    }
    if stack.contains(id) {
        let mut cycle = stack.clone();
        cycle.push(id.clone());
        return Err((
            SkillRejectCode::DependencyCycle,
            format!(
                "cycle: {}",
                cycle
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(" -> ")
            ),
        ));
    }
    let Some(record) = by_id.get(id) else {
        return Err((
            SkillRejectCode::MissingDependency,
            format!("dependency {id} has no skill record"),
        ));
    };
    if !authorization.authorize(id, Action::Activate) {
        return Err((
            SkillRejectCode::Unauthorized,
            format!("dependency {id} is not authorized"),
        ));
    }
    if record.approval != ApprovalState::Approved {
        return Err((
            SkillRejectCode::ApprovalPending,
            format!("dependency {id} is not approved"),
        ));
    }
    if catalog.get(id).is_none() {
        return Err((
            SkillRejectCode::Unavailable,
            format!("dependency {id} is not in the catalog"),
        ));
    }
    if !record.required_tools.is_subset(request.available_tools) {
        return Err((
            SkillRejectCode::MissingTool,
            format!("dependency {id} requires an unavailable tool"),
        ));
    }
    stack.push(id.clone());
    for dependency in &record.dependencies {
        if dependency.kind() == Some(ResourceKind::Skill) {
            visit(
                dependency,
                by_id,
                catalog,
                request,
                authorization,
                already_active,
                visited,
                stack,
                order,
            )?;
        } else if catalog.get(dependency).is_none() {
            return Err((
                SkillRejectCode::MissingDependency,
                format!("required resource {dependency} is not in the catalog"),
            ));
        }
    }
    stack.pop();
    visited.insert(id.clone());
    order.push(id.clone());
    Ok(())
}
