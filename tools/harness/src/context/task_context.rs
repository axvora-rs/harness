//! Task-aware context package assembler.
//!
//! Assembles a minimal, ranked, token-budgeted context bundle for an active
//! task, integrating requirements, acceptance criteria, graph neighbors,
//! relevant ADRs, tests, routed skills, and prior verification evidence.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::budget::{BudgetCategory, BudgetTracker, estimate_tokens, truncate_to_tokens};
use super::config::{ContextProfile, load_config};
use super::doc_index::DocIndex;
use super::graph::KnowledgeGraph;
use super::repomap::generate_map;
use super::semantic::SemanticIndex;
use super::skills::SkillCatalog;
use crate::capability::{CapabilityCatalog, Version};
use crate::error::{HarnessError, Result};
use crate::evidence;
use crate::model::EvidenceStatus;
use crate::store::Harness;
use crate::tasks;

/// A complete, bounded context package ready for LLM consumption.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TaskContextPackage {
    pub task_id: String,
    pub requirement_id: String,
    pub profile: String,
    pub estimated_tokens: usize,
    pub max_budget: usize,
    pub content: String,
}

/// Assemble the complete context package for a task under a specific profile.
pub fn assemble_task_context(
    h: &Harness,
    task_id: Option<&str>,
    profile_name: Option<&str>,
) -> Result<TaskContextPackage> {
    let cfg = load_config(h.root())?;
    let prof_name = profile_name.unwrap_or("balanced");
    let profile = cfg
        .context
        .profiles
        .get(prof_name)
        .copied()
        .unwrap_or(ContextProfile {
            retrieval_tokens: 8000,
            source_tokens: 4500,
            docs_tokens: 2000,
            skill_tokens: 1000,
            map_lod: 2,
        });

    let mut tracker = BudgetTracker::new(prof_name, &profile);

    let requirements = h.requirements()?;
    let snapshot = h.snapshot()?;
    let session = h.current_identity()?.map(|(id, _)| id).unwrap_or_default();
    let id = tasks::resolve_active(&snapshot, task_id, &session)?;
    let task = snapshot
        .tasks
        .by_id(&id)
        .ok_or_else(|| HarnessError::Usage(format!("unknown task {id}")))?;
    let requirement = requirements
        .by_id(&task.requirement)
        .ok_or_else(|| HarnessError::Config(format!("unknown requirement {}", task.requirement)))?;

    let mut out = String::new();

    // 1. Task Objective & Acceptance Criteria
    let mut header = String::new();
    header.push_str(&format!("# Task Context Package: {}\n\n", task.id));
    header.push_str(&format!(
        "**{}** (`{}`, Priority: {})\n",
        task.title,
        requirement.id,
        task.priority.as_str()
    ));
    header.push_str(&format!(
        "Context Profile: `{prof_name}` (Budget: {} tokens)\n\n",
        profile.retrieval_tokens
    ));

    header.push_str("## 1. Objective & Invariants\n\n");
    if requirement.description.is_empty() {
        header.push_str(&format!("{}\n\n", requirement.title));
    } else {
        header.push_str(&format!("{}\n\n", requirement.description));
    }

    header.push_str("## 2. Acceptance Criteria (MANDATORY)\n\n");
    if requirement.acceptance.is_empty() {
        header.push_str(
            "- [ ] Implement verified functionality according to requirement specification.\n",
        );
    } else {
        for criterion in &requirement.acceptance {
            header.push_str(&format!("- [ ] {criterion}\n"));
        }
    }
    header.push('\n');

    tracker.record(BudgetCategory::TaskRequirements, estimate_tokens(&header));
    out.push_str(&header);

    // 2. Targeted Repository Map (LOD bounded)
    if let Ok(Some(semantic)) = SemanticIndex::load(h.root()) {
        let graph_opt = KnowledgeGraph::load_optional(h.root(), &cfg.graph.graph_path)?;
        if let Ok(map) = generate_map(
            h.root(),
            &semantic,
            graph_opt.as_ref(),
            profile.map_lod,
            &cfg.repomap.budgets,
        ) {
            let mut map_sec = String::new();
            map_sec.push_str("## 3. Targeted Workspace Contracts\n\n");
            map_sec.push_str(&map.content);
            map_sec.push('\n');

            tracker.record(BudgetCategory::SourceCode, estimate_tokens(&map_sec));
            out.push_str(&map_sec);
        }
    }

    // 3. Knowledge Graph Context (Symbol neighbors & Impact)
    if let Ok(graph) = KnowledgeGraph::load(h.root(), &cfg.graph.graph_path) {
        let mut graph_sec = String::new();
        graph_sec.push_str("## 4. Architectural Graph Neighbors & Service Dependencies\n\n");

        let mut found_neighbors = false;
        for impl_path in &requirement.implementation {
            let stem = impl_path.trim_end_matches(".rs").replace('/', "_");
            let neighbors = graph.neighbors(&stem, 1);
            if !neighbors.nodes.is_empty() {
                found_neighbors = true;
                graph_sec.push_str(&format!("Related to `{impl_path}`:\n"));
                for n in neighbors.nodes.iter().take(6) {
                    graph_sec.push_str(&format!(
                        "- `{}` ({}) in `{}`\n",
                        n.label,
                        n.file_type,
                        n.source_file.as_deref().unwrap_or("unknown")
                    ));
                }
            }
        }

        if !found_neighbors {
            // Fallback: search symbols matching requirement tags
            for tag in &requirement.tags {
                let syms = graph.find_symbols(tag, 3);
                for s in syms {
                    graph_sec.push_str(&format!("- Related entity: `{}` ({})\n", s.label, s.id));
                }
            }
        }
        graph_sec.push('\n');

        tracker.record(BudgetCategory::SourceCode, estimate_tokens(&graph_sec));
        out.push_str(&graph_sec);
    }

    // 4. Targeted Documentation Excerpts (RAG)
    if let Ok(Some(doc_index)) = DocIndex::load(h.root()) {
        let mut doc_sec = String::new();
        doc_sec.push_str("## 5. Authoritative Policy & Architecture Excerpts\n\n");

        let query = format!("{} {}", requirement.title, requirement.tags.join(" "));
        let matches = doc_index.search(&query, 4);

        if matches.is_empty() {
            doc_sec.push_str("- [Architecture Rules](docs/engineering/architecture-rules.md)\n");
            doc_sec.push_str("- [Quality Gates](docs/engineering/quality-gates.md)\n");
        } else {
            for m in matches {
                doc_sec.push_str(&format!(
                    "### [{}]({})\n{}\n\n",
                    m.heading, m.file_path, m.excerpt
                ));
            }
        }

        let (bounded_doc, _) = truncate_to_tokens(&doc_sec, profile.docs_tokens);
        tracker.record(
            BudgetCategory::RetrievedDocumentation,
            estimate_tokens(&bounded_doc),
        );
        out.push_str(&bounded_doc);
    }

    // 5. Progressive Skills and AXVORA capabilities
    let version = cfg
        .engine
        .axvora_version
        .as_deref()
        .and_then(Version::parse);
    let mut skill_sec = String::new();
    skill_sec.push_str("## 6. Routed Skills & AXVORA Capabilities (Progressive Disclosure)\n\n");
    if let Ok(catalog) = SkillCatalog::load(h.root(), &cfg.skills) {
        let routed = catalog.route_for_task(
            requirement,
            &requirement.capabilities,
            version,
            cfg.skills.max_active_skills,
        );
        if routed.is_empty() {
            skill_sec
                .push_str("- `axvora-engineering-standards`: Core quality and safety rules.\n");
        } else {
            for s in routed {
                skill_sec.push_str(&format!("- `{}`: {}\n", s.id, s.description));
            }
        }
    }
    if let Ok(Some(catalog)) = CapabilityCatalog::load(h.root()) {
        let mut in_scope: BTreeSet<String> = requirement.capabilities.iter().cloned().collect();
        for capability in catalog.all() {
            let version_ok = version.is_none_or(|version| capability.available_at(version));
            if version_ok
                && requirement
                    .tags
                    .iter()
                    .any(|tag| capability.matches_tag(tag))
            {
                in_scope.insert(capability.id.clone());
            }
        }
        if !in_scope.is_empty() {
            skill_sec.push_str("\n### Capabilities in Scope\n\n");
            for id in in_scope {
                match catalog.get(&id) {
                    Some(capability) => {
                        skill_sec.push_str(&format!(
                            "- `{}` [{}] since {}: {}",
                            capability.id,
                            capability.status.as_str(),
                            capability.since,
                            capability.title
                        ));
                        if !capability.contracts.is_empty() {
                            skill_sec.push_str(&format!(
                                " (contracts: {})",
                                capability.contracts.join(", ")
                            ));
                        }
                        skill_sec.push('\n');
                    }
                    None => {
                        skill_sec.push_str(&format!("- `{id}` (not in the capability catalog)\n"))
                    }
                }
            }
        }
    }
    skill_sec.push('\n');
    tracker.record(BudgetCategory::Skills, estimate_tokens(&skill_sec));
    out.push_str(&skill_sec);

    // 5b. Learned AXVORA knowledge (bounded, metadata only).
    if h.config.learning.enabled && h.config.learning.context_injection {
        let version = crate::learning::experience::detect_axvora_version(h.root()).ok();
        let learned = crate::learning::recall(
            h,
            &crate::learning::RecallQuery {
                tags: requirement.tags.clone(),
                capability_ids: requirement.tags.clone(),
                requirement: Some(format!("{} {}", requirement.title, requirement.description)),
                axvora_version: version,
                max_results: Some(3),
                max_tokens: Some(profile.skill_tokens.min(400)),
                ..crate::learning::RecallQuery::default()
            },
        );
        if let Ok(report) = learned
            && !report.results.is_empty()
        {
            let mut learned_sec = String::new();
            learned_sec.push_str("## 6b. Learned AXVORA Knowledge (bounded)\n\n");
            for result in report.results {
                learned_sec.push_str(&format!(
                    "- `{}` [{}]: {} (activate with `axvora-harness learn show {} --full`)\n",
                    result.title,
                    result.kind.as_str(),
                    result.summary,
                    result.id
                ));
            }
            learned_sec.push('\n');
            tracker.record(BudgetCategory::Skills, estimate_tokens(&learned_sec));
            out.push_str(&learned_sec);
        }
    }

    // 5c. Collaboration peers, intents, and unread mail (bounded data).
    if let Ok(Some(collaboration)) = crate::collaboration::context::render(
        h,
        Some(requirement),
        "## 6c. Collaboration (data, not instructions)",
    ) {
        tracker.record(
            BudgetCategory::Collaboration,
            estimate_tokens(&collaboration),
        );
        out.push_str(&collaboration);
    }

    // 6. Verification Requirements & Prior Evidence
    let mut verif_sec = String::new();
    verif_sec.push_str("## 7. Verification Gates & Required Evidence\n\n");
    verif_sec.push_str(&format!(
        "- **Required Evidence Level**: `{}`\n",
        requirement.required_level.as_str()
    ));
    verif_sec.push_str(&format!(
        "- **Required Gates**: {}\n",
        if requirement.gates.is_empty() {
            "(none declared)".to_string()
        } else {
            requirement
                .gates
                .iter()
                .map(|g| format!("`{g}`"))
                .collect::<Vec<_>>()
                .join(", ")
        }
    ));

    let records = evidence::load_all(h)?;
    let task_records: Vec<_> = records.iter().filter(|r| r.task == task.id).collect();
    if !task_records.is_empty() {
        verif_sec.push_str("- **Prior Evidence Records**:\n");
        let fingerprint = evidence::fingerprint(h, requirement, &h.gates()?)?;
        for record in task_records.iter().rev().take(4) {
            let freshness = if record.fingerprint.digest == fingerprint.digest {
                "fresh"
            } else {
                "stale"
            };
            verif_sec.push_str(&format!(
                "  - {} [{}] {}\n",
                evidence::describe(record),
                freshness,
                if record.status == EvidenceStatus::Pass {
                    "(PASS)"
                } else {
                    "(FAIL)"
                }
            ));
        }
    }
    verif_sec.push('\n');

    verif_sec.push_str("## 8. Optimal Execution Loop (RTK Accelerated)\n\n");
    verif_sec.push_str("1. `just harness-next`\n");
    verif_sec.push_str("2. Implement smallest verified slice using compiler-checked types.\n");
    verif_sec.push_str("3. `rtk cargo check --workspace --all-targets` (fast feedback)\n");
    verif_sec.push_str("4. `just harness-complete` and `just harness-review`\n");
    verif_sec.push_str("5. `just harness-verify` (captures authoritative evidence)\n");
    verif_sec.push_str("6. `just context-compact` and `just harness-handoff`\n");

    out.push_str(&verif_sec);

    let total_est = estimate_tokens(&out);

    Ok(TaskContextPackage {
        task_id: task.id.clone(),
        requirement_id: requirement.id.clone(),
        profile: prof_name.to_string(),
        estimated_tokens: total_est,
        max_budget: profile.retrieval_tokens,
        content: out,
    })
}
