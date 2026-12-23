//! Promotion of approved learned recipes into the repository's existing
//! trusted recipe catalog. The catalog validator is the authority.

use super::artifact::ArtifactKind;
use super::model::LifecycleState;
use super::store::{read_artifacts, write_artifacts, write_history};
use crate::error::{HarnessError, Result};
use crate::graph::IssueSeverity;
use crate::recipe::{Recipe as CatalogRecipe, RecipeCatalog, RecipesFile};
use crate::store::{Harness, now_rfc3339, write_atomic};

/// Promote an approved recipe artifact into the existing trusted recipe
/// catalog. The entry must pass the repository's own recipe validator
/// (capabilities, gates, skills, templates, acceptance) before the catalog is
/// written; an unverified recipe is never promoted.
pub fn apply_catalog(h: &Harness, artifact_id: &str) -> Result<String> {
    h.with_exclusive_lock(|| {
        let mut artifacts = read_artifacts(h)?;
        let artifact = artifacts
            .by_id(artifact_id)
            .cloned()
            .ok_or_else(|| HarnessError::Usage(format!("unknown artifact {artifact_id}")))?;
        if artifact.kind != ArtifactKind::Recipe {
            return Err(HarnessError::Usage(format!(
                "{artifact_id} is not a recipe artifact"
            )));
        }
        if !artifact.can_activate() {
            return Err(HarnessError::Refused(format!(
                "{artifact_id} must be APPROVED with complete validation before promotion"
            )));
        }
        let learned = artifact
            .recipe
            .as_ref()
            .ok_or_else(|| HarnessError::Usage("artifact has no recipe data".to_owned()))?;
        let catalog = RecipeCatalog::load(h.root())?.unwrap_or_default();
        let id = learned.catalog_id();
        if catalog.get(&id).is_some() {
            return Err(HarnessError::Refused(format!(
                "recipe {id} already exists in .harness/recipes.toml"
            )));
        }
        let acceptance = if learned.acceptance.is_empty() {
            let command = learned.test_command.trim();
            if command.is_empty() {
                Vec::new()
            } else {
                vec![command.to_owned()]
            }
        } else {
            learned.acceptance.clone()
        };
        let entry = CatalogRecipe {
            id: id.clone(),
            title: learned.name.clone(),
            summary: learned.when_to_use.clone(),
            since: artifact.provenance.axvora_version.clone(),
            until: None,
            capabilities: learned.capability_ids.clone(),
            skills: learned.skills.clone(),
            gates: artifact.validation.required_gates.clone(),
            architecture: learned.architecture.clone(),
            security: learned.security_notes.clone(),
            config: learned.config.clone(),
            template_dir: learned.template_dir.clone(),
            acceptance,
        };
        let mut recipes = catalog.all().to_vec();
        recipes.push(entry);
        let file = RecipesFile {
            recipes,
            ..RecipesFile::default()
        };
        let capabilities = crate::capability::CapabilityCatalog::load(h.root())?;
        let gates = h.gates().ok();
        let skills = crate::context::load_config(h.root())
            .ok()
            .and_then(|config| crate::context::SkillCatalog::load(h.root(), &config.skills).ok());
        let version = crate::capability::Version::parse(&artifact.provenance.axvora_version);
        let issues = crate::recipe::validate(
            h.root(),
            &RecipeCatalog::new(file.clone()),
            capabilities.as_ref(),
            gates.as_ref(),
            skills.as_ref(),
            version,
        );
        let errors: Vec<String> = issues
            .iter()
            .filter(|issue| issue.severity == IssueSeverity::Error)
            .map(|issue| format!("{}: {}", issue.code, issue.message))
            .collect();
        if !errors.is_empty() {
            return Err(HarnessError::Refused(format!(
                "recipe {id} failed catalog validation: {}",
                errors.join("; ")
            )));
        }
        let text = toml::to_string_pretty(&file)?;
        write_atomic(
            &h.harness_dir().join(crate::recipe::RECIPES_FILE),
            text.as_bytes(),
        )?;
        if let Some(current) = artifacts.by_id_mut(artifact_id) {
            write_history(h, current)?;
            current.revision = current.revision.saturating_add(1);
            current.updated_at = now_rfc3339();
            current.state = LifecycleState::Active;
        }
        write_artifacts(h, &mut artifacts)?;
        let warnings: Vec<String> = issues
            .iter()
            .filter(|issue| issue.severity == IssueSeverity::Warning)
            .map(|issue| format!("{}: {}", issue.code, issue.message))
            .collect();
        Ok(if warnings.is_empty() {
            format!("promoted recipe {id} into .harness/recipes.toml")
        } else {
            format!(
                "promoted recipe {id} into .harness/recipes.toml (warnings: {})",
                warnings.join("; ")
            )
        })
    })
}
