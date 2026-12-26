use super::{Capability, CapabilityIssue};

pub(super) fn detect_dependency_cycles(
    capabilities: &[Capability],
    issues: &mut Vec<CapabilityIssue>,
) {
    let by_id: std::collections::BTreeMap<&str, &Capability> = capabilities
        .iter()
        .map(|capability| (capability.id.as_str(), capability))
        .collect();
    let mut visited = std::collections::BTreeSet::new();
    let mut active = std::collections::BTreeSet::new();
    for capability in capabilities {
        if has_cycle(capability, &by_id, &mut visited, &mut active) {
            issues.push(CapabilityIssue::error(
                Some(&capability.id),
                "capability dependency cycle detected",
            ));
        }
    }
}

fn has_cycle<'a>(
    capability: &'a Capability,
    by_id: &std::collections::BTreeMap<&str, &'a Capability>,
    visited: &mut std::collections::BTreeSet<String>,
    active: &mut std::collections::BTreeSet<String>,
) -> bool {
    if active.contains(&capability.id) {
        return true;
    }
    if !visited.insert(capability.id.clone()) {
        return false;
    }
    active.insert(capability.id.clone());
    let cycle = capability.dependencies.iter().any(|dependency| {
        by_id
            .get(dependency.as_str())
            .is_some_and(|next| has_cycle(next, by_id, visited, active))
    });
    active.remove(&capability.id);
    cycle
}

pub(super) fn resolve_dependencies<'a>(
    capability: &'a Capability,
    available: &std::collections::BTreeMap<&str, &'a Capability>,
    resolved: &mut std::collections::BTreeSet<String>,
    visiting: &mut std::collections::BTreeSet<String>,
) -> bool {
    if resolved.contains(&capability.id) {
        return true;
    }
    if !visiting.insert(capability.id.clone()) {
        return false;
    }
    for dependency in &capability.dependencies {
        let Some(dependency_capability) = available.get(dependency.as_str()) else {
            visiting.remove(&capability.id);
            return false;
        };
        if !resolve_dependencies(dependency_capability, available, resolved, visiting) {
            visiting.remove(&capability.id);
            return false;
        }
    }
    visiting.remove(&capability.id);
    resolved.insert(capability.id.clone());
    true
}
