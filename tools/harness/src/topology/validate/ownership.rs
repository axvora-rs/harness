//! Data ownership and dependency-cycle invariants.

use std::collections::{BTreeMap, BTreeSet};

use crate::graph;
use crate::topology::TopologyFile;

use super::TopologyIssue;

pub(super) fn check_ownership(
    modules: &BTreeMap<&str, &crate::topology::TopologyModule>,
    issues: &mut Vec<TopologyIssue>,
) {
    let mut owners: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for module in modules.values() {
        let mut local = BTreeSet::new();
        for entity in &module.owns {
            if !local.insert(entity.as_str()) {
                issues.push(TopologyIssue::warning(
                    "ownership-duplicate-local",
                    Some(&module.id),
                    format!("module '{}' lists '{}' twice", module.id, entity),
                ));
            }
            owners.entry(entity.as_str()).or_default().push(&module.id);
        }
    }
    for (entity, modules) in owners {
        if modules.len() > 1 {
            issues.push(TopologyIssue::error(
                "ownership-conflict",
                Some(entity),
                format!(
                    "entity '{entity}' is owned by multiple modules: {}",
                    modules.join(", ")
                ),
            ));
        }
    }
}

pub(super) fn check_module_cycles(topology: &TopologyFile, issues: &mut Vec<TopologyIssue>) {
    let nodes: BTreeMap<String, Vec<String>> = topology
        .modules
        .iter()
        .map(|module| (module.id.clone(), module.depends_on.clone()))
        .collect();
    if let Some(cycle) = graph::detect_cycle(&nodes) {
        issues.push(TopologyIssue::error(
            "module-cycle",
            None,
            format!("module dependency cycle: {}", cycle.join(" -> ")),
        ));
    }
}

pub(super) fn check_service_cycles(
    modules: &BTreeMap<&str, &crate::topology::TopologyModule>,
    issues: &mut Vec<TopologyIssue>,
) {
    let mut nodes: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for module in modules.values() {
        nodes.entry(module.service.clone()).or_default();
    }
    for module in modules.values() {
        for dependency in &module.depends_on {
            if let Some(target) = modules.get(dependency.as_str())
                && target.service != module.service
            {
                nodes
                    .entry(module.service.clone())
                    .or_default()
                    .insert(target.service.clone());
            }
        }
    }
    let nodes: BTreeMap<String, Vec<String>> = nodes
        .into_iter()
        .map(|(service, deps)| (service, deps.into_iter().collect()))
        .collect();
    if let Some(cycle) = graph::detect_cycle(&nodes) {
        issues.push(TopologyIssue::warning(
            "service-cycle",
            None,
            format!(
                "service dependency cycle: {} (verify consistency and ownership)",
                cycle.join(" -> ")
            ),
        ));
    }
}
