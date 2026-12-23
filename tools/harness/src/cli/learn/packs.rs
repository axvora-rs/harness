//! CLI adapter for portable knowledge packs.

use super::args::PackCommand;
use super::{Harness, Result, print_json};
use crate::learning::pack::{self, ExportOptions, ImportOptions};

pub(super) fn pack_command(h: &Harness, command: PackCommand, json: bool) -> Result<()> {
    match command {
        PackCommand::Export {
            out,
            ecosystem,
            all,
            artifacts,
        } => {
            let summary = pack::export(
                h,
                &out,
                ExportOptions {
                    ecosystem,
                    all_states: all,
                    artifact_ids: artifacts,
                },
            )?;
            if json {
                print_json(&summary)
            } else {
                println!(
                    "exported {} artifacts from {} to {} ({})",
                    summary.artifacts, summary.scope, summary.path, summary.id
                );
                Ok(())
            }
        }
        PackCommand::Import {
            path,
            dry_run,
            allow_incompatible,
        } => {
            let report = pack::import(
                h,
                &path,
                ImportOptions {
                    dry_run,
                    allow_incompatible,
                },
            )?;
            if json {
                print_json(&report)
            } else {
                println!(
                    "{} pack {}: {} staged ({} stale), {} duplicates",
                    if report.dry_run {
                        "would import"
                    } else {
                        "imported"
                    },
                    report.pack_id,
                    report.imported.len(),
                    report.stale.len(),
                    report.duplicates.len()
                );
                for id in &report.imported {
                    println!("  staged {id}");
                }
                Ok(())
            }
        }
        PackCommand::Validate { path, strict } => {
            let report = pack::validate(h, &path, strict)?;
            if json {
                print_json(&report)
            } else {
                println!(
                    "pack {}: {} artifacts, {} compatible, {} incompatible",
                    report.pack_id,
                    report.artifacts,
                    report.compatible_artifacts,
                    report.incompatible_artifacts.len()
                );
                for warning in &report.warnings {
                    println!("  warning: {warning}");
                }
                Ok(())
            }
        }
        PackCommand::Rollback { pack_id } => {
            let message = crate::learning::pack_ledger::rollback(h, &pack_id)?;
            println!("{message}");
            Ok(())
        }
    }
}
