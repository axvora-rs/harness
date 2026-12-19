//! Token Budget Manager for context allocation and estimation.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::config::ContextProfile;

/// Category of tokens within an agent context window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum BudgetCategory {
    SystemInstructions,
    TaskRequirements,
    ArchitecturePolicies,
    Skills,
    SourceCode,
    RetrievedDocumentation,
    ToolDefinitions,
    ToolResults,
    ConversationHistory,
    AgentMemory,
    ModelOutputReservation,
}

impl BudgetCategory {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SystemInstructions => "system_instructions",
            Self::TaskRequirements => "task_requirements",
            Self::ArchitecturePolicies => "architecture_policies",
            Self::Skills => "skills",
            Self::SourceCode => "source_code",
            Self::RetrievedDocumentation => "retrieved_documentation",
            Self::ToolDefinitions => "tool_definitions",
            Self::ToolResults => "tool_results",
            Self::ConversationHistory => "conversation_history",
            Self::AgentMemory => "agent_memory",
            Self::ModelOutputReservation => "model_output_reservation",
        }
    }
}

/// Token budget allocation and usage tracker for a single session or task context.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BudgetTracker {
    pub profile_name: String,
    pub total_budget: usize,
    pub allocations: BTreeMap<String, usize>,
    pub used: BTreeMap<String, usize>,
}

impl BudgetTracker {
    /// Create a budget tracker from a named context profile.
    pub fn new(profile_name: impl Into<String>, profile: &ContextProfile) -> Self {
        let name = profile_name.into();
        let total = profile.retrieval_tokens;
        let mut allocations = BTreeMap::new();

        allocations.insert(
            BudgetCategory::SourceCode.as_str().to_string(),
            profile.source_tokens,
        );
        allocations.insert(
            BudgetCategory::RetrievedDocumentation.as_str().to_string(),
            profile.docs_tokens,
        );
        allocations.insert(
            BudgetCategory::Skills.as_str().to_string(),
            profile.skill_tokens,
        );
        allocations.insert(BudgetCategory::TaskRequirements.as_str().to_string(), 800);
        allocations.insert(
            BudgetCategory::ArchitecturePolicies.as_str().to_string(),
            1200,
        );
        allocations.insert(BudgetCategory::AgentMemory.as_str().to_string(), 600);

        Self {
            profile_name: name,
            total_budget: total,
            allocations,
            used: BTreeMap::new(),
        }
    }

    /// Record tokens consumed in a category.
    pub fn record(&mut self, category: BudgetCategory, tokens: usize) {
        *self.used.entry(category.as_str().to_string()).or_insert(0) += tokens;
    }

    /// Total tokens consumed across all recorded categories.
    pub fn total_used(&self) -> usize {
        self.used.values().sum()
    }

    /// Remaining tokens under the overall retrieval budget.
    pub fn remaining(&self) -> usize {
        self.total_budget.saturating_sub(self.total_used())
    }

    /// Remaining tokens in a specific category.
    pub fn category_remaining(&self, category: BudgetCategory) -> usize {
        let allocated = self
            .allocations
            .get(category.as_str())
            .copied()
            .unwrap_or(0);
        let consumed = self.used.get(category.as_str()).copied().unwrap_or(0);
        allocated.saturating_sub(consumed)
    }

    /// Check if a candidate text fits within a category's remaining budget.
    pub fn fits(&self, category: BudgetCategory, text: &str) -> bool {
        let estimated = estimate_tokens(text);
        estimated <= self.category_remaining(category) && estimated <= self.remaining()
    }

    /// Generate an audit summary of the budget consumption.
    pub fn summary(&self) -> BudgetSummary {
        let total_used = self.total_used();
        let utilization = if self.total_budget > 0 {
            (total_used as f64 / self.total_budget as f64) * 100.0
        } else {
            0.0
        };

        BudgetSummary {
            profile: self.profile_name.clone(),
            total_budget: self.total_budget,
            total_used,
            utilization_pct: utilization,
            categories: self.used.clone(),
        }
    }
}

/// Budget summary structure for reports and JSON serialization.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BudgetSummary {
    pub profile: String,
    pub total_budget: usize,
    pub total_used: usize,
    pub utilization_pct: f64,
    pub categories: BTreeMap<String, usize>,
}

/// Conservative estimation of token count from UTF-8 source or documentation text.
///
/// Models average ~3.7-4.0 characters per token on mixed Rust code and Markdown.
/// We use 3.8 chars/token + word count heuristic for a safe upper bound.
pub fn estimate_tokens(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    let chars = text.chars().count();
    let words = text.split_whitespace().count();

    // Hybrid estimate: max of character-based (3.8 chars/tok) and word-based (1.3 tokens/word)
    let char_estimate = (chars as f64 / 3.8).ceil() as usize;
    let word_estimate = (words as f64 * 1.3).ceil() as usize;

    char_estimate.max(word_estimate).max(1)
}

/// Truncate text cleanly at sentence or line boundary to fit within a target token count.
pub fn truncate_to_tokens(text: &str, max_tokens: usize) -> (String, bool) {
    let est = estimate_tokens(text);
    if est <= max_tokens {
        return (text.to_string(), false);
    }

    let target_chars = max_tokens * 3;
    if text.len() <= target_chars {
        return (text.to_string(), false);
    }

    let mut truncated = String::new();
    let mut current_tokens = 0;

    for line in text.lines() {
        let line_tokens = estimate_tokens(line);
        if current_tokens + line_tokens > max_tokens {
            break;
        }
        truncated.push_str(line);
        truncated.push('\n');
        current_tokens += line_tokens;
    }

    if truncated.is_empty() {
        // Fallback: character boundary
        let char_limit = text.chars().take(target_chars).collect::<String>();
        truncated = char_limit;
    }

    (truncated, true)
}
