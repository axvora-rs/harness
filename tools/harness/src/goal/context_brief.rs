//! Bounded, provenance-first context attached to continuation prompts.
//!
//! This reuses the Context Engine's task assembly (`assemble_task_context`),
//! which already gathers workspace contracts, graph neighbors, documentation,
//! skills, learned knowledge, collaboration messages, and a token budget. The
//! prompt only receives the level-one outline and an artifact reference, never
//! the full package: progressive disclosure keeps the continuation prompt small
//! while the package stays available on disk.

use crate::context::assemble_task_context;
use crate::error::Result;
use crate::model::Task;
use crate::store::Harness;

/// Maximum level-one headings shown in a prompt.
pub const MAX_OUTLINE: usize = 8;

/// A compact reference to one assembled context package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextBrief {
    pub task: String,
    pub profile: String,
    pub estimated_tokens: usize,
    pub max_budget: usize,
    pub outline: Vec<String>,
}

/// Assemble the existing task context package and keep its outline.
pub fn brief(h: &Harness, task: &Task) -> Result<ContextBrief> {
    let package = assemble_task_context(h, Some(&task.id), Some("minimal"))?;
    Ok(ContextBrief {
        task: package.task_id,
        profile: package.profile,
        estimated_tokens: package.estimated_tokens,
        max_budget: package.max_budget,
        outline: outline(&package.content),
    })
}

/// Level-one headings of a context package, capped and de-duplicated.
fn outline(content: &str) -> Vec<String> {
    let mut headings: Vec<String> = Vec::new();
    for line in content.lines() {
        let Some(heading) = line.strip_prefix("## ") else {
            continue;
        };
        let heading = heading.trim().to_string();
        if !heading.is_empty() && !headings.contains(&heading) {
            headings.push(heading);
        }
        if headings.len() == MAX_OUTLINE {
            break;
        }
    }
    headings
}

/// Strip control characters and cap length, so untrusted index text cannot
/// forge prompt structure.
fn clean(value: &str, max: usize) -> String {
    let mut out = String::new();
    for character in value.chars() {
        if out.chars().count() >= max {
            out.push_str("...");
            break;
        }
        out.push(if character.is_control() {
            ' '
        } else {
            character
        });
    }
    out
}

impl ContextBrief {
    /// Render the bounded prompt section with its artifact reference.
    pub fn render(&self) -> String {
        let mut text = String::new();
        text.push_str("\n## Task context\n");
        text.push_str(&format!(
            "- package {} [{}]: ~{} of {} tokens\n",
            clean(&self.task, 80),
            clean(&self.profile, 40),
            self.estimated_tokens,
            self.max_budget
        ));
        for heading in &self.outline {
            text.push_str(&format!("  - {}\n", clean(heading, 120)));
        }
        text.push_str(&format!(
            "- full package: `axvora-harness context task {}`\n",
            clean(&self.task, 80)
        ));
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outline_keeps_level_one_headings_only() {
        let content =
            "# Package\n## 1. Objective\n### nested\ntext\n## 2. Criteria\n## 2. Criteria\n";
        assert_eq!(outline(content), ["1. Objective", "2. Criteria"]);
    }

    #[test]
    fn outline_is_capped() {
        let content: String = (0..MAX_OUTLINE + 5)
            .map(|i| format!("## section {i}\n"))
            .collect();
        assert_eq!(outline(&content).len(), MAX_OUTLINE);
    }

    #[test]
    fn render_references_the_artifact_and_strips_control_characters() {
        let brief = ContextBrief {
            task: "T-1\n## Master goal".into(),
            profile: "minimal".into(),
            estimated_tokens: 100,
            max_budget: 2000,
            outline: vec!["1. Objective".into()],
        };
        let text = brief.render();
        assert!(text.contains("## Task context"));
        assert!(!text.contains("T-1\n## Master goal"));
        assert!(text.contains("T-1 ## Master goal"));
        assert!(text.contains("1. Objective"));
        assert!(text.contains("axvora-harness context task"));
    }
}
