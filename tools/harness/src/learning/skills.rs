//! Agent Skills integration. Learned skill changes are staged as artifacts
//! and only written to the skills tree after explicit approval. Patches are
//! marker-scoped so re-learning updates its own section instead of rewriting
//! the skill.

use std::fs;
use std::path::{Path, PathBuf};

use super::artifact::{ArtifactKind, KnowledgeArtifact, SkillAction};
use super::model::LifecycleState;
use super::provenance::ensure_safe_skill_target;
use super::store::{LearningPaths, read_artifacts, write_artifacts, write_history};
use crate::error::{HarnessError, Result};
use crate::store::{Harness, now_rfc3339, write_atomic};

/// Structural check of a SKILL.md document against the Agent Skills shape.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SkillValidation {
    pub issues: Vec<String>,
}

impl SkillValidation {
    pub fn is_ok(&self) -> bool {
        self.issues.is_empty()
    }
}

fn frontmatter_value<'a>(frontmatter: &'a str, key: &str) -> Option<&'a str> {
    frontmatter.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        (name.trim() == key).then(|| value.trim().trim_matches(['"', '\'']))
    })
}

/// Validate a complete SKILL.md (frontmatter name/description plus body).
pub fn validate_skill_md(content: &str, target: &str) -> SkillValidation {
    let mut issues = Vec::new();
    let trimmed = content.trim_start();
    if !trimmed.starts_with("---") {
        issues.push("SKILL.md must start with YAML frontmatter".to_owned());
        return SkillValidation { issues };
    }
    let rest = &trimmed[3..];
    let Some((frontmatter, body)) = rest.split_once("\n---") else {
        issues.push("SKILL.md frontmatter is not closed".to_owned());
        return SkillValidation { issues };
    };
    match frontmatter_value(frontmatter, "name") {
        Some(name) if name == target => {}
        Some(name) => issues.push(format!("frontmatter name {name:?} != {target:?}")),
        None => issues.push("frontmatter is missing `name`".to_owned()),
    }
    match frontmatter_value(frontmatter, "description") {
        Some(description) if !description.is_empty() => {}
        _ => issues.push("frontmatter is missing a non-empty `description`".to_owned()),
    }
    if body.trim().is_empty() {
        issues.push("SKILL.md body is empty".to_owned());
    }
    SkillValidation { issues }
}

/// Resolve a skill's SKILL.md path, refusing any escape from the skills tree.
pub fn skill_path(h: &Harness, target: &str) -> Result<PathBuf> {
    ensure_safe_skill_target(target)?;
    let skills_dir = h.config_file.learning.skills_dir()?;
    let root = h.root().join(&skills_dir);
    Ok(root.join(target).join("SKILL.md"))
}

fn ensure_within(h: &Harness, path: &Path) -> Result<()> {
    let skills_root = h.root().join(h.config_file.learning.skills_dir()?);
    let canonical_root = skills_root
        .canonicalize()
        .unwrap_or_else(|_| skills_root.clone());
    let parent = path.parent().unwrap_or(path);
    let canonical_parent = parent
        .canonicalize()
        .unwrap_or_else(|_| parent.to_path_buf());
    if !canonical_parent.starts_with(&canonical_root) {
        return Err(HarnessError::Refused(format!(
            "skill path {} escapes {}",
            path.display(),
            skills_root.display()
        )));
    }
    Ok(())
}

fn marker_start(artifact_id: &str) -> String {
    format!("<!-- axvora-learning:{artifact_id}:start -->")
}

fn marker_end(artifact_id: &str) -> String {
    format!("<!-- axvora-learning:{artifact_id}:end -->")
}

fn render_section(artifact: &KnowledgeArtifact) -> Result<String> {
    let skill = artifact
        .skill
        .as_ref()
        .ok_or_else(|| HarnessError::Usage("artifact has no skill proposal".to_owned()))?;
    let heading = skill
        .section
        .clone()
        .unwrap_or_else(|| artifact.title.clone());
    Ok(format!(
        "{}\n## {}\n\n{}\n{}\n",
        marker_start(&artifact.id),
        heading,
        skill.content.trim(),
        marker_end(&artifact.id)
    ))
}

fn replace_section(existing: &str, artifact: &KnowledgeArtifact) -> Result<String> {
    let start = marker_start(&artifact.id);
    let end = marker_end(&artifact.id);
    let Some(start_index) = existing.find(&start) else {
        return Err(HarnessError::Usage(format!(
            "no learned section for {} in the target skill; use append_section",
            artifact.id
        )));
    };
    let Some(relative_end) = existing[start_index..].find(&end) else {
        return Err(HarnessError::State(format!(
            "learned section for {} has an unterminated marker block",
            artifact.id
        )));
    };
    let end_index = start_index + relative_end + end.len();
    let section = render_section(artifact)?;
    Ok(format!(
        "{}{}{}",
        &existing[..start_index],
        section.trim_end(),
        &existing[end_index..]
    ))
}

fn prune_skill_backups(h: &Harness, target: &str) -> Result<()> {
    let dir = LearningPaths::new(h.root()).skill_backups().join(target);
    if !dir.is_dir() {
        return Ok(());
    }
    let keep = h.config_file.learning.curator_max_history;
    let mut files: Vec<std::path::PathBuf> = fs::read_dir(&dir)?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .collect();
    files.sort();
    let excess = files.len().saturating_sub(keep);
    for path in files.into_iter().take(excess) {
        fs::remove_file(path)?;
    }
    Ok(())
}

/// Apply an approved skill artifact to the skills tree.
pub fn apply(h: &Harness, artifact_id: &str) -> Result<String> {
    h.with_exclusive_lock(|| {
        let mut store = read_artifacts(h)?;
        let artifact = store
            .by_id(artifact_id)
            .cloned()
            .ok_or_else(|| HarnessError::Usage(format!("unknown artifact {artifact_id}")))?;
        if artifact.kind != ArtifactKind::Skill {
            return Err(HarnessError::Usage(format!(
                "{artifact_id} is not a skill artifact"
            )));
        }
        if artifact.state != LifecycleState::Approved {
            return Err(HarnessError::Refused(format!(
                "{artifact_id} is {}; approval is required before applying",
                artifact.state.as_str()
            )));
        }
        if !artifact.can_activate() {
            return Err(HarnessError::Refused(format!(
                "{artifact_id} lacks complete validation, provenance, or approval"
            )));
        }
        let skill = artifact
            .skill
            .as_ref()
            .ok_or_else(|| HarnessError::Usage("artifact has no skill proposal".to_owned()))?;
        let path = skill_path(h, &skill.target)?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        ensure_within(h, &path)?;
        let existing = match fs::read_to_string(&path) {
            Ok(text) => Some(text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        if let Some(previous) = &existing {
            let backup = LearningPaths::new(h.root())
                .skill_backups()
                .join(&skill.target)
                .join(format!("{}.md", now_rfc3339().replace(':', "-")));
            write_atomic(&backup, previous.as_bytes())?;
            prune_skill_backups(h, &skill.target)?;
        }
        let updated = match skill.action {
            SkillAction::Create => {
                if existing.is_some() {
                    return Err(HarnessError::Refused(format!(
                        "skill {} already exists; use append_section or replace_section",
                        skill.target
                    )));
                }
                let validation = validate_skill_md(&skill.content, &skill.target);
                if !validation.is_ok() {
                    return Err(HarnessError::Usage(format!(
                        "invalid SKILL.md: {}",
                        validation.issues.join("; ")
                    )));
                }
                format!(
                    "{}\n\n<!-- axvora-learning:provenance id={} task={} revision={} evidence={} -->\n",
                    skill.content.trim_end(),
                    artifact.id,
                    artifact.provenance.source_task,
                    artifact.provenance.repository_revision,
                    artifact.provenance.evidence_ids.join(",")
                )
            }
            SkillAction::AppendSection => {
                let existing = existing.as_deref().ok_or_else(|| {
                    HarnessError::Usage(format!(
                        "skill {} does not exist; use create",
                        skill.target
                    ))
                })?;
                if existing.contains(&marker_start(&artifact.id)) {
                    return Err(HarnessError::Usage(format!(
                        "{} is already present in {}; use replace_section",
                        artifact.id, skill.target
                    )));
                }
                format!(
                    "{}\n\n{}\n",
                    existing.trim_end(),
                    render_section(&artifact)?
                )
            }
            SkillAction::ReplaceSection => {
                let existing = existing.as_deref().ok_or_else(|| {
                    HarnessError::Usage(format!("skill {} does not exist", skill.target))
                })?;
                format!("{}\n", replace_section(existing, &artifact)?.trim_end())
            }
        };
        write_atomic(&path, updated.as_bytes())?;

        if let Some(current) = store.by_id_mut(artifact_id) {
            write_history(h, current)?;
            current.revision = current.revision.saturating_add(1);
            current.updated_at = now_rfc3339();
            current.state = LifecycleState::Active;
        }
        write_artifacts(h, &mut store)?;
        Ok(format!(
            "applied {artifact_id} to {} ({})",
            skill.target,
            path.display()
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skill_frontmatter_requires_matching_name_and_description() {
        let valid =
            "---\nname: axvora-retry\ndescription: Retry AXVORA calls safely\n---\n\n# Retry\n";
        assert!(validate_skill_md(valid, "axvora-retry").is_ok());
        assert!(!validate_skill_md(valid, "other").is_ok());
        assert!(!validate_skill_md("# no frontmatter", "axvora-retry").is_ok());
        let missing_description = "---\nname: axvora-retry\n---\n\n# Retry\n";
        assert!(!validate_skill_md(missing_description, "axvora-retry").is_ok());
    }
}
