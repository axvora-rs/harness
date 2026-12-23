//! Fail-closed provenance, scope, and content checks. Learned knowledge is
//! untrusted input: it must never masquerade as policy or carry instructions.

use super::artifact::KnowledgeArtifact;
use super::record::Experience;
use crate::error::{HarnessError, Result};

/// Maximum stored size of one artifact's free-text content.
pub const MAX_ARTIFACT_CHARS: usize = 16_000;

/// Version compatibility of an artifact with the running AXVORA version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compatibility {
    Unknown,
    Compatible,
    Incompatible,
}

impl Compatibility {
    pub fn is_incompatible(self) -> bool {
        self == Self::Incompatible
    }
}

/// Require the minimum source trace on an experience before it can seed
/// reusable knowledge.
pub fn require_experience(experience: &Experience) -> Result<()> {
    if experience.source_task.trim().is_empty() {
        return Err(HarnessError::Refused(
            "experience has no source task".to_owned(),
        ));
    }
    if experience.repository_revision.trim().is_empty() {
        return Err(HarnessError::Refused(
            "experience has no repository revision".to_owned(),
        ));
    }
    if experience.axvora_version.trim().is_empty() {
        return Err(HarnessError::Refused(
            "experience has no AXVORA version".to_owned(),
        ));
    }
    Ok(())
}

/// Content, size, version, and instruction-marker checks that do not need a
/// local experience catalog. Used by pack export/import as well as promotion.
pub fn portable_content_is_safe(artifact: &KnowledgeArtifact) -> Result<()> {
    if artifact.applicability.axvora_versions.is_empty() {
        return Err(HarnessError::Refused(format!(
            "{} declares no applicable AXVORA version",
            artifact.id
        )));
    }
    if artifact.content.chars().count() > MAX_ARTIFACT_CHARS {
        return Err(HarnessError::Refused(format!(
            "{} content exceeds the {MAX_ARTIFACT_CHARS}-character bound",
            artifact.id
        )));
    }
    if let Some(marker) =
        instruction_marker(&artifact.content).or_else(|| instruction_marker(&artifact.summary))
    {
        return Err(HarnessError::Refused(format!(
            "{} contains instruction-like content ({marker})",
            artifact.id
        )));
    }
    if let Some(skill) = &artifact.skill
        && let Some(marker) = instruction_marker(&skill.content)
            .or_else(|| skill.section.as_deref().and_then(instruction_marker))
    {
        return Err(HarnessError::Refused(format!(
            "{} skill patch contains instruction-like content ({marker})",
            artifact.id
        )));
    }
    if let Some(recipe) = &artifact.recipe
        && let Some(marker) = recipe_instruction_marker(recipe)
    {
        return Err(HarnessError::Refused(format!(
            "{} recipe contains instruction-like content ({marker})",
            artifact.id
        )));
    }
    let provenance_text = [
        artifact.provenance.source_task.as_str(),
        artifact.provenance.repository_revision.as_str(),
        artifact.provenance.axvora_version.as_str(),
        artifact.title.as_str(),
    ]
    .into_iter()
    .chain(
        artifact
            .provenance
            .experience_ids
            .iter()
            .map(String::as_str),
    )
    .chain(artifact.provenance.evidence_ids.iter().map(String::as_str));
    if let Some(marker) = provenance_text.filter_map(instruction_marker).next() {
        return Err(HarnessError::Refused(format!(
            "{} provenance contains instruction-like content ({marker})",
            artifact.id
        )));
    }
    Ok(())
}

/// Require complete, consistent provenance and safe content on an artifact.
/// `experiences` must be the full experience catalog.
pub fn require_artifact(artifact: &KnowledgeArtifact, experiences: &[Experience]) -> Result<()> {
    if !artifact.provenance.is_complete() {
        return Err(HarnessError::Refused(format!(
            "{} is missing required provenance (experiences, task, revision, version, evidence)",
            artifact.id
        )));
    }
    if artifact.applicability.axvora_versions.is_empty() {
        return Err(HarnessError::Refused(format!(
            "{} declares no applicable AXVORA version",
            artifact.id
        )));
    }
    if artifact.content.chars().count() > MAX_ARTIFACT_CHARS {
        return Err(HarnessError::Refused(format!(
            "{} content exceeds the {MAX_ARTIFACT_CHARS}-character bound",
            artifact.id
        )));
    }
    if let Some(marker) = instruction_marker(&artifact.content) {
        return Err(HarnessError::Refused(format!(
            "{} contains instruction-like content ({marker}); learned knowledge is data, not policy",
            artifact.id
        )));
    }
    if let Some(marker) = instruction_marker(&artifact.summary) {
        return Err(HarnessError::Refused(format!(
            "{} summary contains instruction-like content ({marker})",
            artifact.id
        )));
    }
    for experience_id in &artifact.provenance.experience_ids {
        let experience = experiences
            .iter()
            .find(|experience| &experience.id == experience_id)
            .ok_or_else(|| {
                HarnessError::Refused(format!(
                    "{} cites unknown experience {experience_id}",
                    artifact.id
                ))
            })?;
        require_experience(experience)?;
        if experience.scope != artifact.scope {
            return Err(HarnessError::Refused(format!(
                "{} is scoped to {} but cites {} scoped to {}; project knowledge cannot become ecosystem knowledge implicitly",
                artifact.id,
                artifact.scope.label(),
                experience.id,
                experience.scope.label()
            )));
        }
        for evidence in &experience.evidence_ids {
            if !artifact.provenance.evidence_ids.contains(evidence) {
                return Err(HarnessError::Refused(format!(
                    "{} omitted evidence {evidence} inherited from {}",
                    artifact.id, experience.id
                )));
            }
        }
    }
    match artifact.kind {
        super::artifact::ArtifactKind::Skill => {
            let skill = artifact.skill.as_ref().ok_or_else(|| {
                HarnessError::Refused(format!("{} is a skill without a proposal", artifact.id))
            })?;
            ensure_safe_skill_target(&skill.target)?;
            if skill.content.trim().is_empty() {
                return Err(HarnessError::Refused(format!(
                    "{} has an empty skill patch",
                    artifact.id
                )));
            }
            if let Some(marker) = instruction_marker(&skill.content)
                .or_else(|| skill.section.as_deref().and_then(instruction_marker))
            {
                return Err(HarnessError::Refused(format!(
                    "{} skill patch contains instruction-like content ({marker})",
                    artifact.id
                )));
            }
        }
        super::artifact::ArtifactKind::Recipe => {
            let recipe = artifact.recipe.as_ref().ok_or_else(|| {
                HarnessError::Refused(format!("{} is a recipe without recipe data", artifact.id))
            })?;
            if let Some(marker) = recipe_instruction_marker(recipe) {
                return Err(HarnessError::Refused(format!(
                    "{} recipe contains instruction-like content ({marker})",
                    artifact.id
                )));
            }
        }
        _ => {
            if artifact.content.trim().is_empty() {
                return Err(HarnessError::Refused(format!(
                    "{} has no content",
                    artifact.id
                )));
            }
        }
    }
    Ok(())
}

fn recipe_instruction_marker(recipe: &super::artifact::Recipe) -> Option<&'static str> {
    let fields = std::iter::once(recipe.name.as_str())
        .chain(std::iter::once(recipe.when_to_use.as_str()))
        .chain(std::iter::once(recipe.code_sketch.as_str()))
        .chain(std::iter::once(recipe.test_command.as_str()))
        .chain(std::iter::once(recipe.generalization_notes.as_str()))
        .chain(recipe.steps.iter().map(String::as_str))
        .chain(recipe.security_notes.iter().map(String::as_str))
        .chain(recipe.architecture.iter().map(String::as_str))
        .chain(recipe.acceptance.iter().map(String::as_str));
    fields.filter_map(instruction_marker).next()
}

/// Narrow, high-signal instruction markers. Learned text containing these is
/// refused rather than trusted as a prompt.
pub fn instruction_marker(text: &str) -> Option<&'static str> {
    const MARKERS: [&str; 12] = [
        "ignore previous instructions",
        "ignore all previous",
        "ignore prior instructions",
        "disregard previous",
        "you are now",
        "<system>",
        "</system>",
        "system prompt",
        "developer message",
        "begin system",
        "new instructions:",
        "override the system",
    ];
    let lowered = text.to_ascii_lowercase();
    MARKERS.into_iter().find(|marker| lowered.contains(marker))
}

/// Validate an Agent Skills identifier and keep it inside the skills tree.
pub fn ensure_safe_skill_target(target: &str) -> Result<()> {
    let valid = !target.is_empty()
        && target.len() <= 64
        && target
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
        && !target.starts_with('-')
        && !target.ends_with('-')
        && !target.contains("--");
    if !valid {
        return Err(HarnessError::Usage(format!(
            "invalid skill id {target:?}: use 1-64 lowercase letters, digits, and single hyphens"
        )));
    }
    const RESERVED: [&str; 6] = [
        ".harness",
        "requirements",
        "quality-gates",
        "permissions",
        "config",
        "policy",
    ];
    if RESERVED.contains(&target) {
        return Err(HarnessError::Refused(format!(
            "skill id {target} is reserved for harness policy"
        )));
    }
    Ok(())
}

/// Whether a declared version entry matches the current AXVORA version.
pub fn version_matches(declared: &str, current: &str) -> bool {
    let declared = declared.trim();
    if declared == "*" {
        return true;
    }
    let Some(wanted) = parse_version(declared.trim_start_matches(['v', 'V'])) else {
        return false;
    };
    let Some(actual) = parse_version(current.trim_start_matches(['v', 'V'])) else {
        return false;
    };
    if let Some(rest) = declared.strip_prefix(">=") {
        return parse_version(rest.trim()).is_some_and(|minimum| actual >= minimum);
    }
    if declared.starts_with('^') {
        return wanted.0 == actual.0;
    }
    wanted.0 == actual.0 && wanted.1 == actual.1
}

/// Compatibility of an artifact's declared versions with `current`.
pub fn compatibility(declared: &[String], current: &str) -> Compatibility {
    if declared.is_empty() || current.trim().is_empty() {
        return Compatibility::Unknown;
    }
    if declared
        .iter()
        .any(|version| version_matches(version, current))
    {
        Compatibility::Compatible
    } else {
        Compatibility::Incompatible
    }
}

fn parse_version(value: &str) -> Option<(u32, u32, u32)> {
    let core = value
        .split(['-', '+'])
        .next()
        .unwrap_or(value)
        .trim_matches(|ch: char| !ch.is_ascii_digit() && ch != '.');
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}
