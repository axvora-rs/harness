//! Safe template rendering for recipes.
//!
//! Rendering is two-phase: every template is read and substituted first, and
//! every destination is preflighted before any file is written. Unknown
//! variables, symlinks, or existing destinations abort with no partial output.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::capability::{CapabilityCatalog, Version};
use crate::error::{HarnessError, Result};

use super::Recipe;

/// Options for one render.
#[derive(Clone, Debug)]
pub struct RenderOptions {
    pub target: PathBuf,
    pub force: bool,
    pub dry_run: bool,
    pub variables: BTreeMap<String, String>,
}

/// Outcome of one render.
#[derive(Clone, Debug, Serialize)]
pub struct RenderReport {
    pub recipe: String,
    pub target: String,
    pub created: Vec<String>,
    pub overwritten: Vec<String>,
    pub binary: Vec<String>,
    pub acceptance: Vec<String>,
}

/// Render `recipe` into `options.target`.
pub fn render(
    root: &Path,
    recipe: &Recipe,
    capabilities: Option<&CapabilityCatalog>,
    target_version: Option<Version>,
    options: &RenderOptions,
) -> Result<RenderReport> {
    let template_rel = recipe.template_dir.as_deref().ok_or_else(|| {
        HarnessError::Config(format!("recipe '{}' has no template directory", recipe.id))
    })?;
    let template = root.join(template_rel);
    if !template.is_dir() {
        return Err(HarnessError::Config(format!(
            "recipe template {} is not a directory",
            template.display()
        )));
    }
    if options.target.starts_with(&template) {
        return Err(HarnessError::Usage(
            "render target must be outside the recipe template directory".to_owned(),
        ));
    }

    let mut files = Vec::new();
    collect(&template, Path::new(""), &mut files)?;
    files.sort_by(|left, right| left.0.cmp(&right.0));

    let variables = variables(recipe, capabilities, target_version, &options.variables);
    let mut rendered: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    let mut binary = Vec::new();
    for (relative, source) in &files {
        let bytes = fs::read(source)?;
        match String::from_utf8(bytes) {
            Ok(text) => {
                let text = substitute(&text, &variables).map_err(|key| {
                    HarnessError::Usage(format!(
                        "{}: unknown template variable '{{{{{key}}}}}'",
                        relative.display()
                    ))
                })?;
                rendered.push((relative.clone(), text.into_bytes()));
            }
            Err(error) => {
                binary.push(relative.display().to_string());
                rendered.push((relative.clone(), error.into_bytes()));
            }
        }
    }

    // Preflight every destination before writing anything.
    let mut created = Vec::new();
    let mut overwritten = Vec::new();
    for (relative, _) in &rendered {
        let destination = options.target.join(relative);
        if destination.exists() {
            if !options.force {
                return Err(HarnessError::Refused(format!(
                    "{} already exists; pass --force to overwrite",
                    destination.display()
                )));
            }
            overwritten.push(relative.display().to_string());
        } else {
            created.push(relative.display().to_string());
        }
    }

    if !options.dry_run {
        for (relative, bytes) in &rendered {
            let destination = options.target.join(relative);
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&destination, bytes)?;
        }
    }

    Ok(RenderReport {
        recipe: recipe.id.clone(),
        target: options.target.display().to_string(),
        created,
        overwritten,
        binary,
        acceptance: recipe.acceptance.clone(),
    })
}

fn collect(base: &Path, relative: &Path, out: &mut Vec<(PathBuf, PathBuf)>) -> Result<()> {
    let mut entries: Vec<fs::DirEntry> =
        fs::read_dir(base)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            return Err(HarnessError::Config(format!(
                "recipe template contains a symlink: {}",
                path.display()
            )));
        }
        let child = relative.join(entry.file_name());
        if file_type.is_dir() {
            collect(&path, &child, out)?;
        } else if file_type.is_file() {
            out.push((child, path));
        }
    }
    Ok(())
}

fn variables(
    recipe: &Recipe,
    capabilities: Option<&CapabilityCatalog>,
    target_version: Option<Version>,
    user: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut variables = user.clone();
    variables.insert("recipe.id".to_owned(), recipe.id.clone());
    variables.insert("recipe.title".to_owned(), recipe.title.clone());
    for capability in &recipe.capabilities {
        let Some(entry) = capabilities.and_then(|catalog| catalog.get(capability)) else {
            continue;
        };
        let prefix = format!("capability.{capability}");
        variables.insert(format!("{prefix}.title"), entry.title.clone());
        variables.insert(format!("{prefix}.since"), entry.since.clone());
        if let Some(version) = target_version {
            variables.insert(format!("{prefix}.version"), version.to_string());
        }
        variables.insert(
            format!("{prefix}.crate"),
            entry.crates.first().cloned().unwrap_or_default(),
        );
        variables.insert(
            format!("{prefix}.module"),
            entry
                .crates
                .first()
                .map(|krate| krate.replace('-', "_"))
                .unwrap_or_default(),
        );
        variables.insert(format!("{prefix}.contracts"), entry.contracts.join(", "));
    }
    variables
}

fn substitute(
    text: &str,
    variables: &BTreeMap<String, String>,
) -> std::result::Result<String, String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            return Err(after.trim().to_owned());
        };
        let key = after[..end].trim();
        let value = variables.get(key).ok_or_else(|| key.to_owned())?;
        out.push_str(value);
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    Ok(out)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::substitute;
    use std::collections::BTreeMap;

    #[test]
    fn replaces_known_variables_and_rejects_unknown_ones() {
        let mut variables = BTreeMap::new();
        variables.insert("name".to_owned(), "invoice".to_owned());
        assert_eq!(
            substitute("mod {{ name }};", &variables).expect("rendered"),
            "mod invoice;"
        );
        assert!(substitute("mod {{ missing }};", &variables).is_err());
        assert!(substitute("mod {{ name", &variables).is_err());
    }
}
