//! Contract, adapter, and service deployment invariants.

use std::collections::BTreeMap;

use crate::topology::{
    DeploymentTopology, ModuleLayer, ServiceDeployment, TopologyFile, Transport,
};

use super::TopologyIssue;

pub(super) fn check_contracts(
    modules: &BTreeMap<&str, &crate::topology::TopologyModule>,
    contracts: &BTreeMap<&str, &crate::topology::TopologyContract>,
    issues: &mut Vec<TopologyIssue>,
) {
    for contract in contracts.values() {
        let owner = modules.get(contract.owner.as_str());
        if owner.is_none() {
            issues.push(TopologyIssue::error(
                "contract-unknown-owner",
                Some(&contract.id),
                format!(
                    "contract '{}' is owned by unknown module '{}'",
                    contract.id, contract.owner
                ),
            ));
        }
        if contract.consumers.is_empty() {
            issues.push(TopologyIssue::warning(
                "contract-no-consumers",
                Some(&contract.id),
                format!("contract '{}' has no consumers", contract.id),
            ));
        }
        for consumer in &contract.consumers {
            let Some(consumer_module) = modules.get(consumer.as_str()) else {
                issues.push(TopologyIssue::error(
                    "contract-unknown-consumer",
                    Some(&contract.id),
                    format!(
                        "contract '{}' names unknown consumer module '{consumer}'",
                        contract.id
                    ),
                ));
                continue;
            };
            if consumer == &contract.owner {
                issues.push(TopologyIssue::warning(
                    "contract-self-consumer",
                    Some(&contract.id),
                    format!("contract '{}' is consumed by its owner", contract.id),
                ));
            }
            if let Some(owner_module) = owner {
                if contract.transport == Transport::InProcess
                    && owner_module.service != consumer_module.service
                {
                    issues.push(TopologyIssue::error(
                        "contract-hidden-network",
                        Some(&contract.id),
                        format!(
                            "in-process contract '{}' crosses services '{}' -> '{}'; declare a remote transport",
                            contract.id, owner_module.service, consumer_module.service
                        ),
                    ));
                } else if contract.transport.is_remote()
                    && owner_module.service == consumer_module.service
                {
                    issues.push(TopologyIssue::warning(
                        "contract-needless-network",
                        Some(&contract.id),
                        format!(
                            "contract '{}' uses {} inside one service",
                            contract.id,
                            contract.transport.as_str()
                        ),
                    ));
                }
            }
        }
    }

    // Modules in different services that depend on each other need a contract.
    for module in modules.values() {
        for dependency in &module.depends_on {
            let Some(target) = modules.get(dependency.as_str()) else {
                continue;
            };
            if module.service == target.service {
                continue;
            }
            let covered = contracts.values().any(|contract| {
                (contract.owner == module.id
                    && contract
                        .consumers
                        .iter()
                        .any(|consumer| consumer == &target.id))
                    || (contract.owner == target.id
                        && contract
                            .consumers
                            .iter()
                            .any(|consumer| consumer == &module.id))
            });
            if !covered {
                issues.push(TopologyIssue::warning(
                    "cross-service-dependency-without-contract",
                    Some(&module.id),
                    format!(
                        "module '{}' depends on '{}' across services without a declared contract",
                        module.id, target.id
                    ),
                ));
            }
        }
    }
}

pub(super) fn check_adapters(
    topology: &TopologyFile,
    modules: &BTreeMap<&str, &crate::topology::TopologyModule>,
    contracts: &BTreeMap<&str, &crate::topology::TopologyContract>,
    issues: &mut Vec<TopologyIssue>,
) {
    for adapter in &topology.adapters {
        match modules.get(adapter.module.as_str()) {
            None => issues.push(TopologyIssue::error(
                "adapter-unknown-module",
                Some(&adapter.id),
                format!(
                    "adapter '{}' belongs to unknown module '{}'",
                    adapter.id, adapter.module
                ),
            )),
            Some(module) if module.layer != ModuleLayer::Adapter => {
                issues.push(TopologyIssue::error(
                    "adapter-layer",
                    Some(&adapter.id),
                    format!(
                        "adapter '{}' lives in {} module '{}'; adapters need an adapter module",
                        adapter.id,
                        module.layer.as_str(),
                        module.id
                    ),
                ));
            }
            Some(_) => {}
        }
        if adapter.provider.trim().is_empty() {
            issues.push(TopologyIssue::warning(
                "adapter-provider-missing",
                Some(&adapter.id),
                format!("adapter '{}' names no provider", adapter.id),
            ));
        }
        if adapter.implements.is_empty() {
            issues.push(TopologyIssue::warning(
                "adapter-implements-missing",
                Some(&adapter.id),
                format!("adapter '{}' implements no contract", adapter.id),
            ));
        }
        for contract in &adapter.implements {
            if !contracts.contains_key(contract.as_str()) {
                issues.push(TopologyIssue::error(
                    "adapter-unknown-contract",
                    Some(&adapter.id),
                    format!(
                        "adapter '{}' implements undeclared contract '{contract}'",
                        adapter.id
                    ),
                ));
            }
        }
    }
}

pub(super) fn check_services(
    topology: &TopologyFile,
    modules: &BTreeMap<&str, &crate::topology::TopologyModule>,
    services: &BTreeMap<&str, &crate::topology::TopologyService>,
    issues: &mut Vec<TopologyIssue>,
) {
    let mut used: BTreeMap<&str, usize> = BTreeMap::new();
    for module in modules.values() {
        *used.entry(module.service.as_str()).or_insert(0) += 1;
        if services.is_empty() {
            if module.service != "app" {
                issues.push(TopologyIssue::error(
                    "service-undeclared",
                    Some(&module.id),
                    format!(
                        "module '{}' references service '{}' but no services are declared",
                        module.id, module.service
                    ),
                ));
            }
        } else if !services.contains_key(module.service.as_str()) {
            issues.push(TopologyIssue::error(
                "service-unknown",
                Some(&module.id),
                format!(
                    "module '{}' references unknown service '{}'",
                    module.id, module.service
                ),
            ));
        }
    }
    for service in services.values() {
        if !used.contains_key(service.id.as_str()) {
            issues.push(TopologyIssue::warning(
                "service-empty",
                Some(&service.id),
                format!("service '{}' has no modules", service.id),
            ));
        }
        let expected = match topology.deployment {
            DeploymentTopology::ModularMonolith => Some(ServiceDeployment::Modular),
            DeploymentTopology::IndependentServices => Some(ServiceDeployment::Independent),
            DeploymentTopology::Hybrid => None,
        };
        if let Some(expected) = expected
            && service.deployment != expected
        {
            issues.push(TopologyIssue::error(
                "deployment-mismatch",
                Some(&service.id),
                format!(
                    "service '{}' is {:?} but topology is {}",
                    service.id,
                    service.deployment,
                    topology.deployment.as_str()
                ),
            ));
        }
    }
    if topology.deployment == DeploymentTopology::Hybrid && services.len() < 2 {
        issues.push(TopologyIssue::warning(
            "hybrid-single-service",
            None,
            "hybrid topology declares fewer than two services",
        ));
    }
}
