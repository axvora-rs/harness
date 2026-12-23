//! Deterministic candidate extraction and bounded rendering. Semantic
//! extraction lives in `reflect`; this module never guesses.

use super::artifact::{ArtifactKind, KnowledgeArtifact, Recipe};
use super::model::LifecycleState;
use super::reflect::{CandidateArtifact, ExtractReport, ExtractionEnvelope, extract_from_envelope};
use super::store::{read_artifacts, read_experiences};
use crate::error::{HarnessError, Result};
use crate::store::Harness;

/// Deterministically derive conservative candidates from a structured
/// experience. No semantic guessing: each candidate needs explicit fields.
pub fn extract_deterministic(h: &Harness, experience_id: &str) -> Result<ExtractReport> {
    let experiences = read_experiences(h)?;
    let experience = experiences
        .by_id(experience_id)
        .ok_or_else(|| HarnessError::Usage(format!("unknown experience {experience_id}")))?;
    let mut candidates = Vec::new();
    let uncertainty = "Deterministic extraction: confirm applicability before promotion.";
    if !experience.implementation.failed_approaches.is_empty()
        && !experience.implementation.verified_fixes.is_empty()
    {
        let mut content = String::from("## Failure pattern\n\n");
        for failed in &experience.implementation.failed_approaches {
            content.push_str(&format!(
                "- Failed: {}\n- Error class: {}\n",
                failed.approach, failed.error_class
            ));
        }
        for fix in &experience.implementation.verified_fixes {
            content.push_str(&format!("- Verified fix: {fix}\n"));
        }
        content.push_str(&format!("\n{uncertainty}\n"));
        candidates.push(CandidateArtifact {
            kind: ArtifactKind::FailurePattern.as_str().to_owned(),
            title: format!("Failure pattern from {}", experience.source_task),
            summary: "A failed approach with a verified resolution.".to_owned(),
            content,
            axvora_versions: vec![experience.axvora_version.clone()],
            required_gates: experience.validation.gate_ids.clone(),
            skill: None,
            recipe: None,
        });
    }
    if experience.validation.compilation == Some(true)
        && experience.validation.tests == Some(true)
        && !experience.implementation.successful_patterns.is_empty()
    {
        let recipe = Recipe {
            name: format!("Verified pattern from {}", experience.source_task),
            when_to_use: experience.summary.clone(),
            capability_ids: experience.selected_capabilities.clone(),
            steps: experience.implementation.successful_patterns.clone(),
            code_sketch: String::new(),
            test_command: String::new(),
            security_notes: Vec::new(),
            ..Recipe::default()
        };
        candidates.push(CandidateArtifact {
            kind: ArtifactKind::Recipe.as_str().to_owned(),
            title: recipe.name.clone(),
            summary: "Reusable implementation sequence from a verified task.".to_owned(),
            content: render_recipe(&recipe),
            axvora_versions: vec![experience.axvora_version.clone()],
            required_gates: experience.validation.gate_ids.clone(),
            skill: None,
            recipe: Some(recipe),
        });
    }
    if experience.validation.architecture == Some(true)
        && !experience.implementation.architecture_decisions.is_empty()
    {
        let mut content = String::from("## Architecture constraint\n\n");
        for decision in &experience.implementation.architecture_decisions {
            content.push_str(&format!("- {decision}\n"));
        }
        content.push_str(&format!("\n{uncertainty}\n"));
        candidates.push(CandidateArtifact {
            kind: ArtifactKind::ArchitectureConstraint.as_str().to_owned(),
            title: format!("Architecture decision from {}", experience.source_task),
            summary: "Verified architectural constraint.".to_owned(),
            content,
            axvora_versions: vec![experience.axvora_version.clone()],
            required_gates: experience.validation.gate_ids.clone(),
            skill: None,
            recipe: None,
        });
    }
    if experience.validation.tests == Some(true) {
        for usage in &experience.implementation.api_usage {
            candidates.push(CandidateArtifact {
                kind: ArtifactKind::Fact.as_str().to_owned(),
                title: format!("AXVORA API: {}", usage.api),
                summary: format!("{} API observed in verified use.", usage.capability),
                content: format!(
                    "## AXVORA API usage\n\n- Capability: `{}`\n- API: `{}`\n- Version: `{}`\n\n{}\n",
                    usage.capability,
                    usage.api,
                    usage
                        .axvora_version
                        .as_deref()
                        .unwrap_or(&experience.axvora_version),
                    uncertainty
                ),
                axvora_versions: vec![experience.axvora_version.clone()],
                required_gates: experience.validation.gate_ids.clone(),
                skill: None,
                recipe: None,
            });
        }
    }
    let max = h.config_file.learning.reflection_max_candidates;
    candidates.truncate(max);
    if candidates.is_empty() {
        return Err(HarnessError::Usage(format!(
            "experience {experience_id} has no deterministic reusable signal; use `learn reflect` and submit an agent proposal"
        )));
    }
    extract_from_envelope(
        h,
        experience_id,
        ExtractionEnvelope {
            artifacts: candidates,
        },
    )
}

/// Render a recipe as bounded markdown.
pub fn render_recipe(recipe: &Recipe) -> String {
    let mut out = format!(
        "## {}\n\n**When to use:** {}\n\n",
        recipe.name, recipe.when_to_use
    );
    if !recipe.capability_ids.is_empty() {
        out.push_str(&format!(
            "**Capabilities:** {}\n\n",
            recipe.capability_ids.join(", ")
        ));
    }
    if !recipe.steps.is_empty() {
        out.push_str("### Steps\n\n");
        for (index, step) in recipe.steps.iter().enumerate() {
            out.push_str(&format!("{}. {step}\n", index + 1));
        }
        out.push('\n');
    }
    if !recipe.code_sketch.is_empty() {
        out.push_str(&format!(
            "### Sketch\n\n```\n{}\n```\n\n",
            recipe.code_sketch
        ));
    }
    if !recipe.test_command.is_empty() {
        out.push_str(&format!(
            "### Test\n\n```sh\n{}\n```\n\n",
            recipe.test_command
        ));
    }
    if !recipe.security_notes.is_empty() {
        out.push_str("### Security\n\n");
        for note in &recipe.security_notes {
            out.push_str(&format!("- {note}\n"));
        }
        out.push('\n');
    }
    if !recipe.skills.is_empty() {
        out.push_str(&format!("### Skills\n\n{}\n\n", recipe.skills.join(", ")));
    }
    if !recipe.acceptance.is_empty() {
        out.push_str("### Acceptance\n\n");
        for command in &recipe.acceptance {
            out.push_str(&format!("```sh\n{command}\n```\n"));
        }
        out.push('\n');
    }
    if let Some(template) = &recipe.template_dir {
        out.push_str(&format!("### Template\n\n`{template}`\n\n"));
    }
    if !recipe.generalization_notes.is_empty() {
        out.push_str(&format!(
            "### Generalization\n\n{}\n",
            recipe.generalization_notes
        ));
    }
    out
}

/// Artifacts staged for a project, newest first.
pub fn pending(h: &Harness) -> Result<Vec<KnowledgeArtifact>> {
    let mut artifacts: Vec<_> = read_artifacts(h)?
        .artifacts
        .into_iter()
        .filter(|artifact| {
            matches!(
                artifact.state,
                LifecycleState::Candidate | LifecycleState::Validated
            )
        })
        .collect();
    artifacts.sort_by(|left, right| right.updated_at.cmp(&left.updated_at));
    Ok(artifacts)
}
