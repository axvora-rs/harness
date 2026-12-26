//! `recipe` command: list, inspect, validate, and render application recipes.

use std::collections::BTreeMap;

use super::{Harness, HarnessError, RecipeCommand, Result, print_json};
use crate::capability::CapabilityCatalog;
use crate::context::{SkillCatalog, load_config};
use crate::recipe::{RecipeCatalog, RenderOptions, render, validate};

pub(super) fn recipe_command(
    h: &Harness,
    command: Option<RecipeCommand>,
    json: bool,
) -> Result<()> {
    let catalog = RecipeCatalog::load(h.root())?.ok_or_else(|| {
        HarnessError::Config(format!(
            "{}/recipes.toml is missing",
            h.harness_dir().display()
        ))
    })?;
    match command.unwrap_or(RecipeCommand::List { version: None }) {
        RecipeCommand::List { version } => {
            let version = version
                .map(|version| super::parse_version(&version))
                .transpose()?;
            let recipes: Vec<_> = catalog
                .all()
                .iter()
                .filter(|recipe| version.is_none_or(|version| recipe.applies_at(version)))
                .collect();
            if json {
                print_json(&recipes)
            } else {
                for recipe in recipes {
                    println!("{} [since {}]: {}", recipe.id, recipe.since, recipe.title);
                }
                Ok(())
            }
        }
        RecipeCommand::Show { id } => {
            let recipe = catalog
                .get(&id)
                .ok_or_else(|| HarnessError::Usage(format!("unknown recipe '{id}'")))?;
            if json {
                print_json(recipe)
            } else {
                println!("{}: {}", recipe.id, recipe.title);
                if !recipe.summary.is_empty() {
                    println!("  {}", recipe.summary);
                }
                println!(
                    "  available: {} .. {}",
                    recipe.since,
                    recipe.until.as_deref().unwrap_or("(current)")
                );
                println!("  capabilities: {}", join(&recipe.capabilities));
                println!("  skills: {}", join(&recipe.skills));
                println!("  gates: {}", join(&recipe.gates));
                println!("  config: {}", join(&recipe.config));
                if let Some(template) = &recipe.template_dir {
                    println!("  template: {template}");
                }
                for constraint in &recipe.architecture {
                    println!("  architecture: {constraint}");
                }
                for constraint in &recipe.security {
                    println!("  security: {constraint}");
                }
                for command in &recipe.acceptance {
                    println!("  accept: {command}");
                }
                Ok(())
            }
        }
        RecipeCommand::Check { version, strict } => {
            let version = version
                .map(|version| super::parse_version(&version))
                .transpose()?;
            let capabilities = CapabilityCatalog::load(h.root())?;
            let gates = h.gates()?;
            let context = load_config(h.root())?;
            let skills = SkillCatalog::load(h.root(), &context.skills).ok();
            let issues = validate(
                h.root(),
                &catalog,
                capabilities.as_ref(),
                Some(&gates),
                skills.as_ref(),
                version,
            );
            let errors = issues
                .iter()
                .filter(|issue| issue.severity == crate::graph::IssueSeverity::Error)
                .count();
            let warnings = issues.len() - errors;
            if json {
                print_json(&issues)?;
            } else {
                for issue in &issues {
                    println!(
                        "{:?} [{}] {}{}",
                        issue.severity,
                        issue.code,
                        issue
                            .recipe
                            .as_deref()
                            .map(|recipe| format!("{recipe}: "))
                            .unwrap_or_default(),
                        issue.message
                    );
                }
                println!("recipes: {errors} error(s), {warnings} warning(s)");
            }
            if errors > 0 || (strict && warnings > 0) {
                Err(HarnessError::Config(format!(
                    "recipe validation failed ({errors} error(s), {warnings} warning(s))"
                )))
            } else {
                Ok(())
            }
        }
        RecipeCommand::Render {
            id,
            into,
            version,
            variables,
            force,
            dry_run,
        } => {
            let recipe = catalog
                .get(&id)
                .ok_or_else(|| HarnessError::Usage(format!("unknown recipe '{id}'")))?;
            let capabilities = CapabilityCatalog::load(h.root())?;
            let mut values = BTreeMap::new();
            for pair in variables {
                let (key, value) = pair.split_once('=').ok_or_else(|| {
                    HarnessError::Usage(format!("invalid variable '{pair}'; expected key=value"))
                })?;
                let key = key.trim();
                if key.is_empty() {
                    return Err(HarnessError::Usage(
                        "template variable key cannot be empty".to_owned(),
                    ));
                }
                if values.insert(key.to_owned(), value.to_owned()).is_some() {
                    return Err(HarnessError::Usage(format!(
                        "template variable '{key}' is set twice"
                    )));
                }
            }
            let target = if into.is_absolute() {
                into
            } else {
                h.root().join(into)
            };
            let options = RenderOptions {
                target,
                force,
                dry_run,
                variables: values,
            };
            let version = version
                .map(|value| super::parse_version(&value))
                .transpose()?;
            let report = render(h.root(), recipe, capabilities.as_ref(), version, &options)?;
            if json {
                print_json(&report)?;
            } else {
                for file in &report.created {
                    println!("create {file}");
                }
                for file in &report.overwritten {
                    println!("overwrite {file}");
                }
                for file in &report.binary {
                    println!("binary (copied verbatim) {file}");
                }
                for command in &report.acceptance {
                    println!("accept: {command}");
                }
            }
            Ok(())
        }
    }
}

fn join(items: &[String]) -> String {
    if items.is_empty() {
        "(none)".to_owned()
    } else {
        items.join(", ")
    }
}
