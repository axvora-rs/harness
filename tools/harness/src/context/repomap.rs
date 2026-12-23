//! Aider-style token-budgeted Repository Map generator.
//!
//! Generates hierarchical repository maps across Levels of Detail (LOD 0-4)
//! ranked by graph centrality and public contract importance, bounded strictly
//! by token budgets.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::budget::estimate_tokens;
use super::config::RepoMapBudgets;
use super::graph::KnowledgeGraph;
use super::semantic::{SemanticIndex, SymbolKind};
use crate::error::Result;

/// A formatted repository map bundle.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RepoMap {
    pub lod: u8,
    pub token_estimate: usize,
    pub max_budget: usize,
    pub truncated: bool,
    pub content: String,
}

impl RepoMap {
    /// Persist the map when explicitly requested by a command.
    pub fn cache(&self, root: &Path) -> Result<()> {
        let dir = root.join(".harness/context/maps");
        fs::create_dir_all(&dir)?;
        fs::write(dir.join(format!("map_lod_{}.md", self.lod)), &self.content)?;
        Ok(())
    }
}

/// Generate a repository map for the workspace at the requested Level of Detail (LOD 0-4).
pub fn generate_map(
    root: &Path,
    semantic: &SemanticIndex,
    graph: Option<&KnowledgeGraph>,
    lod: u8,
    budgets: &RepoMapBudgets,
) -> Result<RepoMap> {
    let max_budget = match lod {
        0 => budgets.lod_0_tokens,
        1 => budgets.lod_1_tokens,
        2 => budgets.lod_2_tokens,
        3 => budgets.lod_3_tokens,
        _ => usize::MAX,
    };

    let mut map_content = String::new();

    match lod {
        0 => render_lod_0(semantic, &mut map_content),
        1 => render_lod_1(semantic, graph, &mut map_content),
        2 => render_lod_2(semantic, graph, max_budget, &mut map_content),
        3 => render_lod_3(semantic, graph, max_budget, &mut map_content),
        _ => render_lod_4(root, semantic, &mut map_content),
    }

    let token_estimate = estimate_tokens(&map_content);
    let truncated = token_estimate > max_budget;

    Ok(RepoMap {
        lod,
        token_estimate,
        max_budget,
        truncated,
        content: map_content,
    })
}

/// LOD 0: Workspace overview (crates, roles, total symbols).
fn render_lod_0(semantic: &SemanticIndex, out: &mut String) {
    out.push_str("# AXVORA Workspace Map — LOD 0 (Overview)\n\n");
    out.push_str(&format!(
        "Workspace: {} crates, {} files, {} indexed symbols\n\n",
        semantic.crate_count, semantic.file_count, semantic.symbol_count
    ));

    out.push_str("## Crate Ecosystem\n\n");
    let by_crate = semantic.symbols_by_crate();
    for (name, syms) in by_crate {
        let pub_count = syms.iter().filter(|s| s.is_public).count();
        let traits = syms.iter().filter(|s| s.kind == SymbolKind::Trait).count();
        let structs = syms.iter().filter(|s| s.kind == SymbolKind::Struct).count();
        out.push_str(&format!(
            "- `{name}`: {pub_count} pub symbols ({traits} traits, {structs} structs)\n"
        ));
    }
}

/// LOD 1: Crates and primary public contracts.
fn render_lod_1(semantic: &SemanticIndex, _graph: Option<&KnowledgeGraph>, out: &mut String) {
    out.push_str("# AXVORA Workspace Map — LOD 1 (Crates & Core Contracts)\n\n");

    let by_crate = semantic.symbols_by_crate();
    for (crate_name, syms) in by_crate {
        out.push_str(&format!("## `{crate_name}`\n"));

        let core_contracts: Vec<_> = syms
            .iter()
            .filter(|s| {
                s.is_public
                    && matches!(
                        s.kind,
                        SymbolKind::Trait | SymbolKind::Struct | SymbolKind::Enum
                    )
            })
            .take(6)
            .collect();

        if core_contracts.is_empty() {
            out.push_str("*(internal or leaf crate)*\n\n");
            continue;
        }

        for sym in core_contracts {
            let doc = sym.doc_summary.as_deref().unwrap_or("");
            let doc_snippet = if doc.is_empty() {
                String::new()
            } else {
                format!(" — {}", doc.chars().take(60).collect::<String>())
            };
            out.push_str(&format!(
                "- `{}` ({}){}\n",
                sym.name,
                sym.kind.as_str(),
                doc_snippet
            ));
        }
        out.push('\n');
    }
}

/// LOD 2: Relevant modules, public signatures, trait definitions (budget-bounded).
fn render_lod_2(
    semantic: &SemanticIndex,
    graph: Option<&KnowledgeGraph>,
    budget: usize,
    out: &mut String,
) {
    out.push_str("# AXVORA Workspace Map — LOD 2 (Public Signatures & Modules)\n\n");

    let mut ranked_symbols = semantic.symbols.clone();

    // Rank symbols by public visibility, kind weight, and knowledge graph degree
    ranked_symbols.sort_by_key(|s| {
        let is_pub = if s.is_public { 0 } else { 1 };
        let kind_prio = match s.kind {
            SymbolKind::Trait => 1,
            SymbolKind::Struct => 2,
            SymbolKind::Enum => 3,
            SymbolKind::Function => 4,
            SymbolKind::Method => 5,
            SymbolKind::Impl => 6,
            _ => 7,
        };
        let graph_deg = graph
            .and_then(|g| g.nodes_by_id.get(&s.name.to_lowercase()))
            .and_then(|n| n.degree)
            .unwrap_or(0);

        (is_pub, kind_prio, std::cmp::Reverse(graph_deg))
    });

    let mut current_tokens = estimate_tokens(out);
    let mut by_crate: BTreeMap<String, Vec<&_>> = BTreeMap::new();

    for sym in &ranked_symbols {
        if !sym.is_public && sym.kind != SymbolKind::Trait {
            continue;
        }
        let sym_line = format!(
            "  - `{}` [{}:{}]\n",
            sym.signature, sym.file_path, sym.line_start
        );
        let line_tokens = estimate_tokens(&sym_line);

        if current_tokens + line_tokens > budget {
            break;
        }

        by_crate
            .entry(sym.crate_name.clone())
            .or_default()
            .push(sym);
        current_tokens += line_tokens;
    }

    for (crate_name, syms) in by_crate {
        out.push_str(&format!("### `{crate_name}`\n"));
        for sym in syms {
            out.push_str(&format!(
                "- `{}` [{}:{}]\n",
                sym.signature, sym.file_path, sym.line_start
            ));
        }
        out.push('\n');
    }
}

/// LOD 3: Deep signatures, implementations, and internal helpers.
fn render_lod_3(
    semantic: &SemanticIndex,
    _graph: Option<&KnowledgeGraph>,
    budget: usize,
    out: &mut String,
) {
    out.push_str("# AXVORA Workspace Map — LOD 3 (Deep Signatures & Implementations)\n\n");

    let mut current_tokens = estimate_tokens(out);
    let by_crate = semantic.symbols_by_crate();

    for (crate_name, syms) in by_crate {
        if current_tokens >= budget {
            break;
        }
        out.push_str(&format!("### `{crate_name}`\n"));

        for sym in syms.iter().take(15) {
            let line = format!(
                "- `{}` ({}) — `{}:{}`\n",
                sym.signature,
                sym.kind.as_str(),
                sym.file_path,
                sym.line_start
            );
            let cost = estimate_tokens(&line);
            if current_tokens + cost > budget {
                break;
            }
            out.push_str(&line);
            current_tokens += cost;
        }
        out.push('\n');
    }
}

/// LOD 4: Full source reference summary (when explicit deep code inspection is needed).
fn render_lod_4(root: &Path, semantic: &SemanticIndex, out: &mut String) {
    out.push_str("# AXVORA Workspace Map — LOD 4 (Full Source Index)\n\n");

    let by_crate = semantic.symbols_by_crate();
    for (crate_name, syms) in by_crate {
        out.push_str(&format!("## Crate `{crate_name}`\n"));
        let mut files = BTreeMap::new();
        for s in syms {
            files.entry(s.file_path.clone()).or_insert(0usize);
        }
        for (f, _) in files {
            let full = root.join(&f);
            let lines = fs::read_to_string(&full)
                .map(|s| s.lines().count())
                .unwrap_or(0);
            out.push_str(&format!("- `{f}` ({lines} lines)\n"));
        }
        out.push('\n');
    }
}
