//! `topology` command: validate deployment topology documents.

use super::{Harness, HarnessError, Result, TopologyCommand, print_json};
use crate::topology::{TopologyFile, check};

pub(super) fn topology_command(
    h: &Harness,
    command: Option<TopologyCommand>,
    json: bool,
) -> Result<()> {
    match command.unwrap_or(TopologyCommand::Show) {
        TopologyCommand::Check { path } => {
            let path = path.unwrap_or_else(|| h.harness_dir().join(crate::topology::TOPOLOGY_FILE));
            let topology = TopologyFile::load(&path)?;
            let report = check(&topology);
            if json {
                print_json(&report)?;
            } else {
                for issue in &report.issues {
                    println!(
                        "{:?} [{}] {}{}",
                        issue.severity,
                        issue.code,
                        issue
                            .subject
                            .as_deref()
                            .map(|subject| format!("{subject}: "))
                            .unwrap_or_default(),
                        issue.message
                    );
                }
                println!(
                    "topology '{}' ({}): {} module(s), {} service(s), {} contract(s), {} adapter(s) — {} error(s), {} warning(s)",
                    report.name,
                    report.deployment,
                    report.modules,
                    report.services,
                    report.contracts,
                    report.adapters,
                    report.errors,
                    report.warnings
                );
            }
            if report.failed() {
                Err(HarnessError::Config(format!(
                    "topology validation failed with {} error(s)",
                    report.errors
                )))
            } else {
                Ok(())
            }
        }
        TopologyCommand::Show => {
            let topology = TopologyFile::load_from_root(h.root())?.ok_or_else(|| {
                HarnessError::Config(format!(
                    "{}/{} is missing",
                    h.harness_dir().display(),
                    crate::topology::TOPOLOGY_FILE
                ))
            })?;
            if json {
                print_json(&topology)
            } else {
                println!(
                    "topology '{}' [{}]",
                    topology.name,
                    topology.deployment.as_str()
                );
                for module in &topology.modules {
                    println!(
                        "  module {} ({}, service {}){}",
                        module.id,
                        module.layer.as_str(),
                        module.service,
                        if module.owns.is_empty() {
                            String::new()
                        } else {
                            format!(" owns {}", module.owns.join(", "))
                        }
                    );
                }
                for contract in &topology.contracts {
                    println!(
                        "  contract {} owner {} via {}",
                        contract.id,
                        contract.owner,
                        contract.transport.as_str()
                    );
                }
                for service in &topology.services {
                    println!("  service {} ({:?})", service.id, service.deployment);
                }
                Ok(())
            }
        }
    }
}
