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
    /// Resource ids this skill needs before it can activate, such as
    /// `skill:tenancy` or `mcp_tool:github/create_issue`.
    #[serde(default)]
    pub dependencies: Vec<String>,
    /// MCP tool names (`server/tool`) that must be available.
    #[serde(default)]
    pub required_tools: Vec<String>,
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
