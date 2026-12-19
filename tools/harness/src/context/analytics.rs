//! Token usage analytics and context optimization metrics.
//!
//! Tracks input tokens, output tokens, cached tokens, tool output compression
//! savings, graph query counts, and cache hit rates per task and per session.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::Result;

/// A single recorded token optimization event or task metric.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UsageEvent {
    pub timestamp: String,
    pub task_id: Option<String>,
    pub operation: String,
    pub estimated_input_tokens: usize,
    pub estimated_output_tokens: usize,
    pub tool_raw_bytes: usize,
    pub tool_compressed_bytes: usize,
    pub graph_queries: usize,
    pub cache_hits: usize,
}

/// Aggregated analytics record stored in `.harness/context/metrics/usage_metrics.json`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UsageAnalytics {
    pub version: u32,
    pub last_updated: String,
    pub total_events: usize,
    pub total_input_tokens: usize,
    pub total_output_tokens: usize,
    pub total_raw_tool_bytes: usize,
    pub total_compressed_tool_bytes: usize,
    pub total_bytes_saved: usize,
    pub overall_tool_compression_pct: f64,
    pub total_graph_queries: usize,
    pub total_cache_hits: usize,
    pub events: Vec<UsageEvent>,
}

impl UsageAnalytics {
    /// Load analytics from `.harness/context/metrics/usage_metrics.json`.
    pub fn load(root: &Path) -> Result<Self> {
        let path = root.join(".harness/context/metrics/usage_metrics.json");
        if !path.is_file() {
            return Ok(Self::default());
        }
        let content = fs::read_to_string(&path)?;
        let analytics: Self = serde_json::from_str(&content)?;
        Ok(analytics)
    }

    /// Save analytics to `.harness/context/metrics/usage_metrics.json`.
    pub fn save(&self, root: &Path) -> Result<()> {
        let metrics_dir = root.join(".harness/context/metrics");
        fs::create_dir_all(&metrics_dir)?;
        let path = metrics_dir.join("usage_metrics.json");
        let content = serde_json::to_string_pretty(self)?;
        fs::write(&path, content)?;
        Ok(())
    }

    /// Record a new usage event and recompute aggregates.
    pub fn record_event(&mut self, event: UsageEvent) {
        self.total_input_tokens += event.estimated_input_tokens;
        self.total_output_tokens += event.estimated_output_tokens;
        self.total_raw_tool_bytes += event.tool_raw_bytes;
        self.total_compressed_tool_bytes += event.tool_compressed_bytes;
        self.total_graph_queries += event.graph_queries;
        self.total_cache_hits += event.cache_hits;

        self.total_bytes_saved = self
            .total_raw_tool_bytes
            .saturating_sub(self.total_compressed_tool_bytes);
        if self.total_raw_tool_bytes > 0 {
            self.overall_tool_compression_pct =
                (self.total_bytes_saved as f64 / self.total_raw_tool_bytes as f64) * 100.0;
        }

        self.events.push(event);
        self.total_events = self.events.len();
        self.last_updated = crate::store::now_rfc3339();
    }

    /// Render human-readable usage summary.
    pub fn render_report(&self) -> String {
        let mut out = String::new();
        out.push_str("# AXVORA Token & Context Analytics Report\n\n");
        out.push_str(&format!("Last updated: `{}`\n\n", self.last_updated));

        out.push_str("## Overall Metrics\n\n");
        out.push_str(&format!(
            "- Total optimization events: `{}`\n",
            self.total_events
        ));
        out.push_str(&format!(
            "- Total input tokens tracked: `{}`\n",
            self.total_input_tokens
        ));
        out.push_str(&format!(
            "- Total output tokens tracked: `{}`\n",
            self.total_output_tokens
        ));
        out.push_str(&format!(
            "- Total graph queries: `{}`\n",
            self.total_graph_queries
        ));
        out.push_str(&format!(
            "- Total cache hits: `{}`\n\n",
            self.total_cache_hits
        ));

        out.push_str("## Tool Output Compression (RTK / Filter)\n\n");
        out.push_str(&format!(
            "- Raw tool output bytes: `{}` bytes (~{} tokens)\n",
            self.total_raw_tool_bytes,
            self.total_raw_tool_bytes / 4
        ));
        out.push_str(&format!(
            "- Compressed tool bytes: `{}` bytes (~{} tokens)\n",
            self.total_compressed_tool_bytes,
            self.total_compressed_tool_bytes / 4
        ));
        out.push_str(&format!(
            "- Net bytes saved: `{}` bytes (~{} tokens)\n",
            self.total_bytes_saved,
            self.total_bytes_saved / 4
        ));
        out.push_str(&format!(
            "- Overall tool compression rate: `{:.1}%`\n\n",
            self.overall_tool_compression_pct
        ));

        if !self.events.is_empty() {
            out.push_str("## Recent Events\n\n");
            for ev in self.events.iter().rev().take(10) {
                out.push_str(&format!(
                    "- `{}` [{}]: {} input tokens, {} raw / {} comp bytes (task: `{}`)\n",
                    ev.operation,
                    ev.timestamp,
                    ev.estimated_input_tokens,
                    ev.tool_raw_bytes,
                    ev.tool_compressed_bytes,
                    ev.task_id.as_deref().unwrap_or("none")
                ));
            }
        }

        out
    }
}
