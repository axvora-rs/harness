//! Progressive skill disclosure and task-aware skill router.
//!
//! Exposes lightweight skill metadata (identifier, summary, trigger tags)
//! initially, loading full SKILL.md bodies only when activated for a task.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::config::SkillsConfig;
use crate::capability::Version;
use crate::error::Result;
use crate::model::Requirement;

/// Lightweight skill metadata manifest for progressive disclosure.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SkillMetadata {
    pub id: String,
    pub title: String,
    pub description: String,
    pub path: String,
    pub activation_tags: Vec<String>,
    pub required_gates: Vec<String>,
}

impl SkillMetadata {
    const CAP_PREFIX: &'static str = "capability:";
    const SINCE_PREFIX: &'static str = "since:";
    const UNTIL_PREFIX: &'static str = "until:";

    /// Capability ids encoded into activation tags for SemVer-stable storage.
    pub fn capabilities(&self) -> impl Iterator<Item = &str> {
        self.activation_tags
            .iter()
            .filter_map(|tag| tag.strip_prefix(Self::CAP_PREFIX))
    }

    pub fn since(&self) -> Option<&str> {
        self.activation_tags
            .iter()
            .find_map(|tag| tag.strip_prefix(Self::SINCE_PREFIX))
    }

    pub fn until(&self) -> Option<&str> {
        self.activation_tags
            .iter()
            .find_map(|tag| tag.strip_prefix(Self::UNTIL_PREFIX))
    }

    /// Whether the skill applies at `version` (always true when unversioned).
    pub fn applies_at(&self, version: Option<Version>) -> bool {
        let Some(version) = version else {
            return true;
        };
        if let Some(since) = self.since() {
            match Version::parse(since) {
                Some(since) if version >= since => {}
                _ => return false,
            }
        }
        if let Some(until) = self.until() {
            match Version::parse(until) {
                Some(until) if version < until => {}
                _ => return false,
            }
        }
        true
    }
}

/// Catalog of discovered skills with progressive disclosure capabilities.
#[derive(Clone, Debug, Default)]
pub struct SkillCatalog {
    pub skills: BTreeMap<String, SkillMetadata>,
}

impl SkillCatalog {
    /// Scan project skill directories (`.agents/skills/` and `skills/`).
    pub fn load(root: &Path, cfg: &SkillsConfig) -> Result<Self> {
        let mut skills = BTreeMap::new();

        let mut dirs = vec![root.join(&cfg.skills_dir)];
        let alt_skills = root.join("skills");
        if alt_skills.is_dir() {
            dirs.push(alt_skills);
        }

        for dir in dirs {
            if !dir.is_dir() {
                continue;
            }
            for entry in fs::read_dir(&dir)? {
                let entry = entry?;
                let path = entry.path();
                if path.is_dir() {
                    let skill_md = path.join("SKILL.md");
                    if skill_md.is_file() {
                        let id = path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .to_string();
                        let rel_path = skill_md
                            .strip_prefix(root)
                            .unwrap_or(&skill_md)
                            .to_string_lossy()
                            .replace('\\', "/");

                        let meta = parse_skill_metadata(&skill_md, &id, &rel_path)?;
                        skills.insert(id, meta);
                    }
                }
            }
        }

        Ok(Self { skills })
    }

    /// Route relevant skills for a requirement using tags and progressive disclosure.
    pub fn route_for_requirement(
        &self,
        requirement: &Requirement,
        max_active: usize,
    ) -> Vec<&SkillMetadata> {
        self.route_for_task(requirement, &[], None, max_active)
    }

    /// Route skills using requirement tags, selected capabilities, and version.
    ///
    /// Skills with no `since`/`until` frontmatter apply to every version.
    /// Version-bounded skills whose bounds do not parse are never selected.
    pub fn route_for_task(
        &self,
        requirement: &Requirement,
        capabilities: &[String],
        version: Option<Version>,
        max_active: usize,
    ) -> Vec<&SkillMetadata> {
        let mut scored = Vec::new();

        for skill in self.skills.values() {
            let mut score = 0usize;

            // Check matching tags
            for tag in &requirement.tags {
                if skill.activation_tags.iter().any(|t| t == tag) || skill.id.contains(tag) {
                    score += 10;
                }
            }

            // Check matching gate names
            for gate in &requirement.gates {
                if skill.required_gates.iter().any(|g| g == gate) {
                    score += 5;
                }
            }

            // Check matching capabilities
            for capability in capabilities {
                if skill.capabilities().any(|known| known == capability) {
                    score += 10;
                }
            }

            // Always include baseline engineering standards if code changes are involved
            if skill.id == "axvora-engineering-standards" {
                score += 1;
            }

            if score > 0 && skill.applies_at(version) {
                scored.push((score, skill));
            }
        }

        scored.sort_by_key(|(s, skill)| (std::cmp::Reverse(*s), skill.id.clone()));
        scored
            .into_iter()
            .take(max_active)
            .map(|(_, s)| s)
            .collect()
    }

    /// Load the full markdown body of a skill on-demand when activated.
    pub fn load_full_skill(root: &Path, skill: &SkillMetadata) -> Result<String> {
        let full_path = root.join(&skill.path);
        let content = fs::read_to_string(&full_path)?;
        Ok(content)
    }
}

fn parse_skill_metadata(path: &Path, id: &str, rel_path: &str) -> Result<SkillMetadata> {
    let content = fs::read_to_string(path)?;
    let mut title = id.to_string();
    let mut description = String::new();
    let mut tags = Vec::new();
    let mut capabilities = Vec::new();
    let mut since = None;
    let mut until = None;

    let mut in_frontmatter = false;

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed == "---" {
            in_frontmatter = !in_frontmatter;
            continue;
        }

        if in_frontmatter {
            if let Some(rest) = trimmed.strip_prefix("name:") {
                title = rest.trim().trim_matches('"').to_string();
            } else if let Some(rest) = trimmed.strip_prefix("description:") {
                description = rest.trim().trim_matches('"').to_string();
            } else if let Some(rest) = trimmed.strip_prefix("capabilities:") {
                capabilities = rest
                    .split(',')
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_owned)
                    .collect();
            } else if let Some(rest) = trimmed.strip_prefix("since:") {
                since = Some(rest.trim().trim_matches('"').to_owned());
            } else if let Some(rest) = trimmed.strip_prefix("until:") {
                until = Some(rest.trim().trim_matches('"').to_owned());
            }
        } else if trimmed.starts_with("# ") && title == id {
            title = trimmed.trim_start_matches("# ").trim().to_string();
        } else if description.is_empty() && !trimmed.is_empty() && !trimmed.starts_with('#') {
            description = trimmed.to_string();
        }
    }

    // Infer tags from skill ID
    for part in id.split('-') {
        if part != "axvora" && part.len() > 2 {
            tags.push(part.to_string());
        }
    }

    for capability in capabilities {
        tags.push(format!("{}{capability}", SkillMetadata::CAP_PREFIX));
    }
    if let Some(since) = since {
        tags.push(format!("{}{since}", SkillMetadata::SINCE_PREFIX));
    }
    if let Some(until) = until {
        tags.push(format!("{}{until}", SkillMetadata::UNTIL_PREFIX));
    }

    Ok(SkillMetadata {
        id: id.to_string(),
        title,
        description,
        path: rel_path.to_string(),
        activation_tags: tags,
        required_gates: Vec::new(),
    })
}
