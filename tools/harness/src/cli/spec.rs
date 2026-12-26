//! CLI dispatch for capability discovery and the specification engine.

use super::{CapabilityCommand, Harness, HarnessError, Result, SpecCommand, print_json};
use crate::capability::{Capability, CapabilityCatalog};
use crate::graph::IssueSeverity;
use crate::spec::SpecIssue;

pub(super) fn capability_command(
    h: &Harness,
    command: Option<CapabilityCommand>,
    json: bool,
) -> Result<()> {
    let catalog = CapabilityCatalog::load(h.root())?.unwrap_or_default();
    let verifying = matches!(command, Some(CapabilityCommand::Verify { .. }));
    if !verifying {
        ensure_catalog_valid(&catalog)?;
    }
    match command.unwrap_or(CapabilityCommand::List {
        version: None,
        tags: Vec::new(),
    }) {
        CapabilityCommand::List { version, tags } => {
            let resolved: Vec<&Capability> = match version {
                Some(version) => catalog.resolve(super::parse_version(&version)?, &tags),
                None => catalog
                    .all()
                    .iter()
                    .filter(|capability| {
                        tags.is_empty() || tags.iter().any(|tag| capability.matches_tag(tag))
                    })
                    .collect(),
            };
            if json {
                print_json(&resolved)
            } else {
                for capability in resolved {
                    println!(
                        "{} [{}] since {}: {}",
                        capability.id,
                        capability.status.as_str(),
                        capability.since,
                        capability.title
                    );
                }
                Ok(())
            }
        }
        CapabilityCommand::Show { id } => {
            let capability = catalog
                .get(&id)
                .ok_or_else(|| HarnessError::Usage(format!("unknown capability '{id}'")))?;
            if json {
                print_json(capability)
            } else {
                println!("{}: {}", capability.id, capability.title);
                if !capability.summary.is_empty() {
                    println!("  {}", capability.summary);
                }
                println!("  status: {}", capability.status.as_str());
                println!(
                    "  available: {} .. {}",
                    capability.since,
                    capability.until.as_deref().unwrap_or("(current)")
                );
                if !capability.crates.is_empty() {
                    println!("  crates: {}", capability.crates.join(", "));
                }
                if !capability.tags.is_empty() {
                    println!("  tags: {}", capability.tags.join(", "));
                }
                if !capability.contracts.is_empty() {
                    println!("  contracts: {}", capability.contracts.join(", "));
                }
                if !capability.gates.is_empty() {
                    println!("  gates: {}", capability.gates.join(", "));
                }
                Ok(())
            }
        }
        CapabilityCommand::Resolve {
            version,
            tags,
            require,
        } => {
            let version = super::parse_version(&version)?;
            let unresolved = catalog.unresolved_tags(version, &require);
            if !unresolved.is_empty() {
                return Err(HarnessError::Blocked(format!(
                    "no capability provides required tags at {version}: {}",
                    unresolved.join(", ")
                )));
            }
            let resolved = catalog.resolve(version, &tags);
            if json {
                print_json(&serde_json::json!({
                    "version": version.to_string(),
                    "count": resolved.len(),
                    "capabilities": resolved,
                }))
            } else {
                println!("capabilities for AXVORA {version}: {}", resolved.len());
                for capability in resolved {
                    println!("  {}: {}", capability.id, capability.title);
                }
                Ok(())
            }
        }
        CapabilityCommand::Verify { version, strict } => {
            let version = version
                .map(|version| super::parse_version(&version))
                .transpose()?;
            let workspace = crate::capability::CargoWorkspace::load(h.root())?;
            let requirements = h.requirements().ok();
            let report = crate::capability::verify(
                h.root(),
                &catalog,
                &workspace,
                requirements.as_ref(),
                version,
            );
            if json {
                print_json(&report)?;
            } else {
                for issue in &report.issues {
                    println!(
                        "{:?} {}{}",
                        issue.severity,
                        issue
                            .capability
                            .as_deref()
                            .map(|capability| format!("{capability}: "))
                            .unwrap_or_default(),
                        issue.message
                    );
                }
                for evidence in &report.evidence {
                    println!(
                        "{}: {} @ {} (tree {}) [{}]",
                        evidence.capability_id,
                        evidence.status,
                        evidence.repository_revision,
                        if evidence.source_tree_dirty {
                            "dirty"
                        } else {
                            "clean"
                        },
                        evidence.verification_methods.join(", ")
                    );
                    for package in &evidence.crates {
                        println!(
                            "  crate: {} {} ({})",
                            package.name, package.version, package.source
                        );
                    }
                    for limitation in &evidence.known_limitations {
                        println!("  limitation: {limitation}");
                    }
                }
                println!(
                    "verified {} capability(ies): {} error(s), {} warning(s)",
                    report.checked, report.errors, report.warnings
                );
            }
            if report.failed(strict) {
                Err(HarnessError::Config(format!(
                    "capability verification failed ({} error(s), {} warning(s))",
                    report.errors, report.warnings
                )))
            } else {
                Ok(())
            }
        }
    }
}

pub(super) fn spec_command(h: &Harness, command: SpecCommand, json: bool) -> Result<()> {
    match command {
        SpecCommand::Check { path } => {
            let catalog = CapabilityCatalog::load(h.root())?;
            let gates = h.gates()?;
            let (spec, issues) = crate::spec::load_checked(&path, catalog.as_ref(), Some(&gates))?;
            if json {
                print_json(&serde_json::json!({
                    "ok": !has_errors(&issues),
                    "title": spec.title,
                    "requirements": spec.requirements.len(),
                    "issues": issues,
                }))?;
            } else {
                print_issues(&issues, false);
                if issues.is_empty() {
                    println!(
                        "specification '{}' is valid: {} requirement(s)",
                        spec.title,
                        spec.requirements.len()
                    );
                }
            }
            crate::spec::require_valid(&issues)
        }
        SpecCommand::Plan { path, version } => {
            let version = version
                .map(|version| super::parse_version(&version))
                .transpose()?;
            let catalog = CapabilityCatalog::load(h.root())?;
            let gates = h.gates()?;
            let (spec, issues) = crate::spec::load_checked(&path, catalog.as_ref(), Some(&gates))?;
            print_issues(&issues, json);
            crate::spec::require_valid(&issues)?;
            let plan = crate::spec::build_plan(&spec, h.root(), catalog.as_ref(), version)?;
            if json {
                print_json(&plan)
            } else {
                println!(
                    "plan '{}': {} requirement(s), {} stage(s), ~{} context tokens",
                    plan.title,
                    plan.summary.requirements,
                    plan.summary.stages,
                    plan.summary.estimated_context_tokens
                );
                for stage in &plan.stages {
                    println!(
                        "  stage {}: {}",
                        stage.index + 1,
                        stage.requirements.join(", ")
                    );
                }
                Ok(())
            }
        }
        SpecCommand::Apply {
            path,
            dry_run,
            force,
        } => {
            let catalog = CapabilityCatalog::load(h.root())?;
            let gates = h.gates()?;
            let (spec, issues) = crate::spec::load_checked(&path, catalog.as_ref(), Some(&gates))?;
            print_issues(&issues, json);
            crate::spec::require_valid(&issues)?;
            let mut registry = h.requirements()?;
            let incoming = spec.to_requirements();
            let report = crate::spec::merge(&mut registry, &incoming, force)?;
            if json {
                print_json(&report)?;
            } else {
                println!(
                    "merge: {} added, {} unchanged, {} replaced, {} conflicts",
                    report.added.len(),
                    report.unchanged.len(),
                    report.replaced.len(),
                    report.conflicts.len()
                );
                for id in &report.conflicts {
                    println!("  conflict: {id} (use --force to replace)");
                }
            }
            if report.has_conflicts() {
                return Err(HarnessError::Refused(format!(
                    "{} requirement(s) already exist with different content: {}",
                    report.conflicts.len(),
                    report.conflicts.join(", ")
                )));
            }
            if dry_run {
                println!("dry run: requirements.toml unchanged");
                Ok(())
            } else {
                h.save_requirements(&registry)?;
                println!("requirements.toml updated");
                Ok(())
            }
        }
        SpecCommand::Tasks { path, version, out } => {
            let version = version
                .map(|version| super::parse_version(&version))
                .transpose()?;
            let catalog = CapabilityCatalog::load(h.root())?;
            let gates = h.gates()?;
            let recipes = crate::recipe::RecipeCatalog::load(h.root())?;
            let (spec, issues) = crate::spec::load_checked(&path, catalog.as_ref(), Some(&gates))?;
            print_issues(&issues, json);
            crate::spec::require_valid(&issues)?;
            let report = crate::spec::build_task_bundles(
                &spec,
                h.root(),
                catalog.as_ref(),
                recipes.as_ref(),
                &gates,
                version,
            )?;
            if json {
                print_json(&report)
            } else if let Some(out) = out {
                let directory = if out.is_absolute() {
                    out
                } else {
                    h.root().join(out)
                };
                std::fs::create_dir_all(&directory)?;
                for bundle in &report.bundles {
                    let path = directory.join(format!("{}.md", bundle.id));
                    std::fs::write(&path, &bundle.context)?;
                    println!("{}", path.display());
                }
                Ok(())
            } else {
                for (index, bundle) in report.bundles.iter().enumerate() {
                    if index > 0 {
                        println!("\n---\n");
                    }
                    println!("{}", bundle.context);
                }
                Ok(())
            }
        }
    }
}

fn ensure_catalog_valid(catalog: &CapabilityCatalog) -> Result<()> {
    let errors: Vec<String> = catalog
        .validate()
        .into_iter()
        .filter(|issue| issue.severity == IssueSeverity::Error)
        .map(|issue| issue.message)
        .collect();
    if errors.is_empty() {
        Ok(())
    } else {
        Err(HarnessError::Config(format!(
            "capability catalog is invalid: {}",
            errors.join("; ")
        )))
    }
}

fn has_errors(issues: &[SpecIssue]) -> bool {
    issues
        .iter()
        .any(|issue| issue.severity == IssueSeverity::Error)
}

fn print_issues(issues: &[SpecIssue], to_stderr: bool) {
    for issue in issues {
        let target = issue
            .requirement
            .as_deref()
            .map(|requirement| format!("{requirement}: "))
            .unwrap_or_default();
        let line = format!(
            "{:?} [{}] {target}{}",
            issue.severity, issue.code, issue.message
        );
        if to_stderr {
            eprintln!("{line}");
        } else {
            println!("{line}");
        }
    }
}
