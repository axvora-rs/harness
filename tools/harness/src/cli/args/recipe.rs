//! Command-line arguments for recipe operations.

use std::path::PathBuf;

use clap::Subcommand;

/// Recipe subcommands.
#[derive(Subcommand, Debug)]
pub enum RecipeCommand {
    /// List recipes, optionally filtered by AXVORA version.
    List {
        #[arg(long)]
        version: Option<String>,
    },
    /// Show one recipe.
    Show { id: String },
    /// Validate recipes against capabilities, gates, skills, and templates.
    Check {
        #[arg(long)]
        version: Option<String>,
        /// Treat warnings as failures.
        #[arg(long)]
        strict: bool,
    },
    /// Render a recipe template into a directory.
    Render {
        id: String,
        #[arg(long)]
        into: PathBuf,
        /// AXVORA dependency version used for rendered Cargo manifests.
        #[arg(long)]
        version: Option<String>,
        /// Template variable as key=value (repeatable).
        #[arg(long = "set")]
        variables: Vec<String>,
        #[arg(long)]
        force: bool,
        #[arg(long)]
        dry_run: bool,
    },
}
