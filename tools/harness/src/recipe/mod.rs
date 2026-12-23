//! Version-aware, reusable application recipes.
//!
//! A recipe is a reviewed, declarative slice of an AXVORA application: the
//! capabilities it needs, the skills and gates that verify it, its
//! architecture and security constraints, the configuration it expects, and a
//! template directory with executable acceptance commands. Recipes are
//! project-owned so they always target the project's real capability catalog.

mod render;
mod validate;

pub use render::{RenderOptions, RenderReport, render};
pub use validate::{RecipeIssue, validate};

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{HarnessError, Result};
use crate::model::SCHEMA;

/// Harness document holding the recipe catalog.
pub const RECIPES_FILE: &str = "recipes.toml";

fn default_schema() -> u32 {
    SCHEMA
}

fn default_version() -> String {
    "0.1.0".to_owned()
}

/// One reusable application recipe.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Recipe {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default = "default_version")]
    pub since: String,
    #[serde(default)]
    pub until: Option<String>,
    /// Capability ids the recipe requires.
    #[serde(default)]
    pub capabilities: Vec<String>,
    /// Skills an agent should load while implementing it.
    #[serde(default)]
    pub skills: Vec<String>,
    /// Quality gates that verify the result.
    #[serde(default)]
    pub gates: Vec<String>,
    /// Architecture constraints the generated code must keep.
    #[serde(default)]
    pub architecture: Vec<String>,
    /// Security and privacy constraints.
    #[serde(default)]
    pub security: Vec<String>,
    /// Required configuration keys (never secret values).
    #[serde(default)]
    pub config: Vec<String>,
    /// Template directory, relative to the project root.
    #[serde(default)]
    pub template_dir: Option<String>,
    /// Executable acceptance commands.
    #[serde(default)]
    pub acceptance: Vec<String>,
}

impl Recipe {
    /// Whether the recipe applies at `version`.
    pub fn applies_at(&self, version: crate::capability::Version) -> bool {
        let Some(since) = crate::capability::Version::parse(&self.since) else {
            return false;
        };
        if version < since {
            return false;
        }
        match self.until.as_deref().map(crate::capability::Version::parse) {
            Some(Some(until)) => version < until,
            Some(None) => false,
            None => true,
        }
    }
}

/// Serialized recipe catalog document.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct RecipesFile {
    #[serde(default = "default_schema")]
    pub schema: u32,
    #[serde(default)]
    pub recipes: Vec<Recipe>,
}

impl Default for RecipesFile {
    fn default() -> Self {
        Self {
            schema: SCHEMA,
            recipes: Vec::new(),
        }
    }
}

/// Loaded recipe catalog.
#[derive(Clone, Debug, Default)]
pub struct RecipeCatalog {
    recipes: Vec<Recipe>,
}

impl RecipeCatalog {
    pub fn new(file: RecipesFile) -> Self {
        Self {
            recipes: file.recipes,
        }
    }

    /// Load `.harness/recipes.toml`, returning `None` when absent.
    pub fn load(root: &Path) -> Result<Option<Self>> {
        let path = root.join(".harness").join(RECIPES_FILE);
        if !path.is_file() {
            return Ok(None);
        }
        let text = fs::read_to_string(&path).map_err(|error| {
            HarnessError::Config(format!("cannot read {}: {error}", path.display()))
        })?;
        let file: RecipesFile = toml::from_str(&text).map_err(|error| {
            HarnessError::Config(format!("cannot parse {}: {error}", path.display()))
        })?;
        Ok(Some(Self::new(file)))
    }

    pub fn all(&self) -> &[Recipe] {
        &self.recipes
    }

    pub fn is_empty(&self) -> bool {
        self.recipes.is_empty()
    }

    pub fn get(&self, id: &str) -> Option<&Recipe> {
        self.recipes.iter().find(|recipe| recipe.id == id)
    }

    /// Recipes that declare any of `capabilities`.
    pub fn for_capabilities(&self, capabilities: &[String]) -> Vec<&Recipe> {
        self.recipes
            .iter()
            .filter(|recipe| {
                recipe
                    .capabilities
                    .iter()
                    .any(|capability| capabilities.iter().any(|wanted| wanted == capability))
            })
            .collect()
    }
}
