//! Persistent repository-local agent memory and session compaction.
//!
//! Stores durable architectural decisions, verified facts, active blockers,
//! and engineering lessons under `.harness/context/memory/`, providing safe
//! session compaction that preserves objectives while discarding noisy logs.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::store::Harness;

/// Scope classification of a persistent memory entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum MemoryScope {
    Decision,
    VerifiedFact,
    Blocker,
    FailureRemediation,
    Lesson,
    SessionHandoff,
}

impl MemoryScope {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Decision => "decision",
            Self::VerifiedFact => "verified_fact",
            Self::Blocker => "blocker",
            Self::FailureRemediation => "failure_remediation",
            Self::Lesson => "lesson",
            Self::SessionHandoff => "session_handoff",
        }
    }
}

/// A structured, verifiable memory entry.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemoryEntry {
    pub id: String,
    pub scope: MemoryScope,
    pub title: String,
    pub content: String,
    pub requirement_id: Option<String>,
    pub source_path: Option<String>,
    pub created_at: String,
    pub verified: bool,
    pub invalidation_rule: Option<String>,
}

/// Persisted memory store for the repository.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MemoryStore {
    pub version: u32,
    pub updated_at: String,
    pub entries: BTreeMap<String, MemoryEntry>,
}

impl MemoryStore {
    /// Load memory store from `.harness/context/memory/agent_memory.json`.
    pub fn load(root: &Path) -> Result<Self> {
        let path = root.join(".harness/context/memory/agent_memory.json");
        if !path.is_file() {
            return Ok(Self::default());
        }
        let content = fs::read_to_string(&path)?;
        let store: Self = serde_json::from_str(&content)?;
        Ok(store)
    }

    /// Save memory store to `.harness/context/memory/agent_memory.json`.
    pub fn save(&self, root: &Path) -> Result<()> {
        let mem_dir = root.join(".harness/context/memory");
        fs::create_dir_all(&mem_dir)?;
        let path = mem_dir.join("agent_memory.json");
        let content = serde_json::to_string_pretty(self)?;
        fs::write(&path, content)?;
        Ok(())
    }

    /// Insert or update an entry.
    pub fn record(&mut self, entry: MemoryEntry) {
        self.entries.insert(entry.id.clone(), entry);
        self.updated_at = crate::store::now_rfc3339();
    }

    /// List entries by scope.
    pub fn entries_by_scope(&self, scope: MemoryScope) -> Vec<&MemoryEntry> {
        self.entries.values().filter(|e| e.scope == scope).collect()
    }
}

/// Compact active session handoff into a clean, low-token summary while preserving invariants.
pub fn compact_session(h: &Harness) -> Result<String> {
    let snapshot = h.snapshot_full()?;
    let requirements = h.requirements()?;
    let active_task = h.current_active_task(&snapshot);

    let session_id = snapshot
        .state
        .session
        .as_ref()
        .map(|s| s.id.clone())
        .unwrap_or_else(|| "none".to_string());

    let mut out = String::new();
    out.push_str("# AXVORA Session State (Compacted)\n\n");
    out.push_str(&format!("Session ID: `{session_id}`\n"));
    out.push_str(&format!(
        "Compacted at: `{}`\n\n",
        crate::store::now_rfc3339()
    ));

    // Active Task
    out.push_str("## Active Task\n\n");
    if let Some(task_id) = &active_task {
        if let Some(task) = snapshot.tasks.by_id(task_id) {
            let req_title = requirements
                .by_id(&task.requirement)
                .map(|r| r.title.as_str())
                .unwrap_or("unknown");
            out.push_str(&format!(
                "- **{}**: {} (`{}`, status: `{}`)\n",
                task.id,
                task.title,
                req_title,
                task.status.as_str()
            ));
        } else {
            out.push_str(&format!("- Active task: `{task_id}`\n"));
        }
    } else {
        out.push_str("- (no active task assigned)\n");
    }
    out.push('\n');

    // Open Blockers
    let open_blockers: Vec<_> = snapshot.open_blockers().collect();
    out.push_str("## Open Blockers\n\n");
    if open_blockers.is_empty() {
        out.push_str("- None.\n");
    } else {
        for b in open_blockers {
            out.push_str(&format!(
                "- `{}` on `{}`: {}\n",
                b.id,
                b.task.as_deref().unwrap_or("general"),
                b.reason.lines().next().unwrap_or("no details")
            ));
        }
    }
    out.push('\n');

    // Tasks completed this session
    out.push_str("## Tasks Completed (This Session)\n\n");
    out.push_str(&format!(
        "- Completed count: {}\n\n",
        snapshot.state.tasks_completed_this_session
    ));

    // Exact Next Action
    out.push_str("## Immediate Next Action\n\n");
    if let Some(task_id) = &active_task {
        out.push_str(&format!(
            "Continue execution for `{task_id}` with `just context-task`.\n"
        ));
    } else {
        out.push_str("Acquire the next ready task with `just harness-next`.\n");
    }

    // Save as memory entry
    let mut mem_store = MemoryStore::load(h.root())?;
    mem_store.record(MemoryEntry {
        id: format!("session_{session_id}"),
        scope: MemoryScope::SessionHandoff,
        title: format!("Compacted Session {session_id}"),
        content: out.clone(),
        requirement_id: None,
        source_path: Some(".harness/handoff.md".to_string()),
        created_at: crate::store::now_rfc3339(),
        verified: true,
        invalidation_rule: Some("Superseded on next harness-handoff".to_string()),
    });
    mem_store.save(h.root())?;

    Ok(out)
}
