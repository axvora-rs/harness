use serde::{Deserialize, Serialize};

use super::schema_default;

// ---------------------------------------------------------------------------
// Skills
// ---------------------------------------------------------------------------

/// One reviewed skill available to the router.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SkillEntry {
    pub name: String,
    pub source: String,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub compatibility: Vec<String>,
    #[serde(default)]
    pub activation: Vec<String>,
    #[serde(default)]
    pub review: String,
    #[serde(default)]
    pub limitations: Vec<String>,
}

impl SkillEntry {
    const DEP_PREFIX: &'static str = "dep:";
    const TOOL_PREFIX: &'static str = "tool:";

    pub fn dependencies(&self) -> Vec<String> {
        self.activation
            .iter()
            .filter_map(|tag| tag.strip_prefix(Self::DEP_PREFIX).map(str::to_owned))
            .collect()
    }

    pub fn required_tools(&self) -> Vec<String> {
        self.activation
            .iter()
            .filter_map(|tag| tag.strip_prefix(Self::TOOL_PREFIX).map(str::to_owned))
            .collect()
    }

    pub fn set_dependencies(&mut self, dependencies: Vec<String>) {
        self.activation
            .retain(|tag| !tag.starts_with(Self::DEP_PREFIX));
        self.activation.extend(
            dependencies
                .into_iter()
                .map(|dep| format!("{}{dep}", Self::DEP_PREFIX)),
        );
    }

    pub fn set_required_tools(&mut self, tools: Vec<String>) {
        self.activation
            .retain(|tag| !tag.starts_with(Self::TOOL_PREFIX));
        self.activation.extend(
            tools
                .into_iter()
                .map(|tool| format!("{}{tool}", Self::TOOL_PREFIX)),
        );
    }
}

/// Tag-to-skill routing rule.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SkillRoute {
    pub tag: String,
    pub skills: Vec<String>,
}

/// Reviewed skill inventory plus routing table.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SkillLock {
    #[serde(default = "schema_default")]
    pub schema: u32,
    #[serde(default)]
    pub skills: Vec<SkillEntry>,
    #[serde(default)]
    pub routes: Vec<SkillRoute>,
}

// ---------------------------------------------------------------------------
// Lessons
// ---------------------------------------------------------------------------

/// A durable engineering lesson produced by a confirmed failure.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Lesson {
    pub id: String,
    pub created_at: String,
    #[serde(default)]
    pub task: Option<String>,
    #[serde(default)]
    pub requirement: Option<String>,
    pub summary: String,
    #[serde(default)]
    pub root_cause: String,
    #[serde(default)]
    pub guardrail: String,
    #[serde(default)]
    pub status: String,
}

/// All recorded lessons.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct LessonsFile {
    #[serde(default = "schema_default")]
    pub schema: u32,
    #[serde(default)]
    pub lessons: Vec<Lesson>,
}
