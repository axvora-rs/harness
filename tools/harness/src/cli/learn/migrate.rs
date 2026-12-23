//! CLI adapter for AXVORA knowledge migration.

use super::args::MigrateCommand;
use super::{Harness, Result, print_json};
use crate::learning::migration;

pub(super) fn migrate_command(h: &Harness, command: MigrateCommand, json: bool) -> Result<()> {
    match command {
        MigrateCommand::Detect { version, apply } => {
            let report = migration::detect(h, version, apply)?;
            if json {
                print_json(&report)
            } else {
                println!(
                    "migration scan for AXVORA {}: {} affected artifacts",
                    report.current_version,
                    report.affected.len()
                );
                for entry in &report.affected {
                    println!("  {} [{}] {}", entry.id, entry.kind.as_str(), entry.title);
                    for reason in &entry.reasons {
                        println!("    - {reason}");
                    }
                }
                if !report.marked_stale.is_empty() {
                    println!("  marked stale: {}", report.marked_stale.join(", "));
                }
                println!("  contract: {}", report.contract["contract"]);
                Ok(())
            }
        }
        MigrateCommand::Apply { path } => {
            let report = migration::apply(h, &path)?;
            if json {
                print_json(&report)
            } else {
                println!(
                    "migration applied: {} updated, {} skipped",
                    report.updated.len(),
                    report.skipped.len()
                );
                for id in &report.updated {
                    println!("  updated {id} (CANDIDATE; revalidate and approve)");
                }
                for skip in &report.skipped {
                    println!("  skipped {skip}");
                }
                Ok(())
            }
        }
    }
}
