//! Topology invariants: layering, ownership, contracts, providers, deployment.

mod boundaries;
mod ownership;

use std::collections::BTreeMap;

use serde::Serialize;

use crate::graph::IssueSeverity;

use super::{ModuleLayer, TopologyFile};

/// One topology finding.
#[derive(Clone, Debug, Serialize)]
pub struct TopologyIssue {
    pub severity: IssueSeverity,
    pub code: &'static str,
    pub subject: Option<String>,
    pub message: String,
}

impl TopologyIssue {
    pub(super) fn error(
        code: &'static str,
        subject: Option<&str>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            severity: IssueSeverity::Error,
            code,
            subject: subject.map(str::to_owned),
            message: message.into(),
        }
    }

    pub(super) fn warning(
        code: &'static str,
        subject: Option<&str>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            severity: IssueSeverity::Warning,
            code,
            subject: subject.map(str::to_owned),
            message: message.into(),
        }
    }
}

/// Result of validating one topology document.
#[derive(Clone, Debug, Serialize)]
pub struct TopologyReport {
    pub name: String,
    pub deployment: String,
    pub modules: usize,
    pub services: usize,
    pub contracts: usize,
    pub adapters: usize,
    pub errors: usize,
    pub warnings: usize,
    pub issues: Vec<TopologyIssue>,
}

impl TopologyReport {
    /// Whether validation found blocking errors.
    pub fn failed(&self) -> bool {
        self.errors > 0
    }
}

/// Validate a topology document.
pub fn check(topology: &TopologyFile) -> TopologyReport {
    let mut issues = Vec::new();
    if topology.name.trim().is_empty() {
        issues.push(TopologyIssue::warning(
            "name-missing",
            None,
            "topology has no name",
        ));
    }
    if topology.modules.is_empty() {
        issues.push(TopologyIssue::error(
            "modules-empty",
            None,
            "topology declares no modules",
        ));
    }

    let modules = unique_modules(topology, &mut issues);
    let services = unique_services(topology, &mut issues);
    let contracts = unique_contracts(topology, &mut issues);
    let _adapters = unique_adapters(topology, &mut issues);

    check_module_dependencies(topology, &modules, &mut issues);
    check_layering(&modules, &mut issues);
    ownership::check_ownership(&modules, &mut issues);
    boundaries::check_contracts(&modules, &contracts, &mut issues);
    boundaries::check_adapters(topology, &modules, &contracts, &mut issues);
    boundaries::check_services(topology, &modules, &services, &mut issues);
    ownership::check_module_cycles(topology, &mut issues);
    ownership::check_service_cycles(&modules, &mut issues);

    let errors = issues
        .iter()
        .filter(|issue| issue.severity == IssueSeverity::Error)
        .count();
    let warnings = issues.len() - errors;
    TopologyReport {
        name: topology.name.clone(),
        deployment: topology.deployment.as_str().to_owned(),
        modules: topology.modules.len(),
        services: topology.services.len(),
        contracts: topology.contracts.len(),
        adapters: topology.adapters.len(),
        errors,
        warnings,
        issues,
    }
}

fn unique_modules<'a>(
    topology: &'a TopologyFile,
    issues: &mut Vec<TopologyIssue>,
) -> BTreeMap<&'a str, &'a super::TopologyModule> {
    let mut modules = BTreeMap::new();
    for module in &topology.modules {
        if module.id.trim().is_empty() {
            issues.push(TopologyIssue::error(
                "module-id-empty",
                None,
                "module has an empty id",
            ));
        } else if modules.insert(module.id.as_str(), module).is_some() {
            issues.push(TopologyIssue::error(
                "module-duplicate",
                Some(&module.id),
                format!("duplicate module id '{}'", module.id),
            ));
        }
    }
    modules
}

fn unique_services<'a>(
    topology: &'a TopologyFile,
    issues: &mut Vec<TopologyIssue>,
) -> BTreeMap<&'a str, &'a super::TopologyService> {
    let mut services = BTreeMap::new();
    for service in &topology.services {
        if services.insert(service.id.as_str(), service).is_some() {
            issues.push(TopologyIssue::error(
                "service-duplicate",
                Some(&service.id),
                format!("duplicate service id '{}'", service.id),
            ));
        }
    }
    services
}

fn unique_contracts<'a>(
    topology: &'a TopologyFile,
    issues: &mut Vec<TopologyIssue>,
) -> BTreeMap<&'a str, &'a super::TopologyContract> {
    let mut contracts = BTreeMap::new();
    for contract in &topology.contracts {
        if contracts.insert(contract.id.as_str(), contract).is_some() {
            issues.push(TopologyIssue::error(
                "contract-duplicate",
                Some(&contract.id),
                format!("duplicate contract id '{}'", contract.id),
            ));
        }
    }
    contracts
}

fn unique_adapters<'a>(
    topology: &'a TopologyFile,
    issues: &mut Vec<TopologyIssue>,
) -> BTreeMap<&'a str, &'a super::TopologyAdapter> {
    let mut adapters = BTreeMap::new();
    for adapter in &topology.adapters {
        if adapters.insert(adapter.id.as_str(), adapter).is_some() {
            issues.push(TopologyIssue::error(
                "adapter-duplicate",
                Some(&adapter.id),
                format!("duplicate adapter id '{}'", adapter.id),
            ));
        }
    }
    adapters
}

fn check_module_dependencies(
    topology: &TopologyFile,
    modules: &BTreeMap<&str, &super::TopologyModule>,
    issues: &mut Vec<TopologyIssue>,
) {
    for module in &topology.modules {
        for dependency in &module.depends_on {
            if dependency == &module.id {
                issues.push(TopologyIssue::error(
                    "module-self-dependency",
                    Some(&module.id),
                    format!("module '{}' depends on itself", module.id),
                ));
            } else if !modules.contains_key(dependency.as_str()) {
                issues.push(TopologyIssue::error(
                    "module-unknown-dependency",
                    Some(&module.id),
                    format!(
                        "module '{}' depends on unknown module '{dependency}'",
                        module.id
                    ),
                ));
            }
        }
    }
}

fn check_layering(
    modules: &BTreeMap<&str, &super::TopologyModule>,
    issues: &mut Vec<TopologyIssue>,
) {
    for module in modules.values() {
        for dependency in &module.depends_on {
            let Some(target) = modules.get(dependency.as_str()) else {
                continue;
            };
            if !layer_allowed(module.layer, target.layer) {
                issues.push(TopologyIssue::error(
                    "layer-violation",
                    Some(&module.id),
                    format!(
                        "{} module '{}' must not depend on {} module '{}'",
                        module.layer.as_str(),
                        module.id,
                        target.layer.as_str(),
                        target.id
                    ),
                ));
            }
        }
    }
}

/// Allowed dependency directions. Dependencies point inward or sideways,
/// never from a core layer out to an adapter.
fn layer_allowed(from: ModuleLayer, to: ModuleLayer) -> bool {
    match from {
        ModuleLayer::Domain => matches!(to, ModuleLayer::Domain),
        ModuleLayer::Application => {
            matches!(to, ModuleLayer::Domain | ModuleLayer::Application)
        }
        ModuleLayer::Infrastructure => matches!(
            to,
            ModuleLayer::Domain | ModuleLayer::Application | ModuleLayer::Infrastructure
        ),
        ModuleLayer::Adapter => true,
    }
}
