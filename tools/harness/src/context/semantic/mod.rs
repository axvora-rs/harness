//! Rust-native semantic code indexer.
//!
//! Extracts crates, modules, structs, enums, traits, implementations,
//! functions, methods, visibility boundaries, feature gates, and tests across
//! the AXVORA workspace.
//!
//! Layout: the persisted index model lives here; [`discovery`] finds workspace
//! crates and Rust files, and [`parser`] extracts symbols from them.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::context::text;
use crate::error::Result;

mod discovery;
mod parser;

use discovery::{collect_rs_files, discover_workspace_crates};
use parser::parse_rust_file;

/// Kind of Rust symbol extracted by the semantic indexer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum SymbolKind {
    Crate,
    Module,
    Struct,
    Enum,
    Trait,
    Impl,
    Function,
    Method,
    Constant,
    TypeAlias,
    Test,
}

impl SymbolKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Crate => "crate",
            Self::Module => "module",
            Self::Struct => "struct",
            Self::Enum => "enum",
            Self::Trait => "trait",
            Self::Impl => "impl",
            Self::Function => "function",
            Self::Method => "method",
            Self::Constant => "constant",
            Self::TypeAlias => "type_alias",
            Self::Test => "test",
        }
    }
}

/// A structured semantic code symbol.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SemanticSymbol {
    pub name: String,
    pub kind: SymbolKind,
    pub crate_name: String,
    pub file_path: String,
    pub line_start: usize,
    pub line_end: usize,
    pub signature: String,
    pub is_public: bool,
    pub feature_gate: Option<String>,
    pub doc_summary: Option<String>,
    pub dependencies: Vec<String>,
}

/// Complete persisted semantic code index.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SemanticIndex {
    pub version: u32,
    pub generated_at: String,
    pub crate_count: usize,
    pub file_count: usize,
    pub symbol_count: usize,
    pub symbols: Vec<SemanticSymbol>,
}

impl SemanticIndex {
    /// Save the semantic index to `.harness/context/index/semantic_index.json`.
    pub fn save(&self, root: &Path) -> Result<()> {
        let index_dir = root.join(".harness/context/index");
        fs::create_dir_all(&index_dir)?;
        let path = index_dir.join("semantic_index.json");
        let content = serde_json::to_string_pretty(self)?;
        fs::write(&path, content)?;
        Ok(())
    }

    /// Load the semantic index from disk if present.
    pub fn load(root: &Path) -> Result<Option<Self>> {
        let path = root.join(".harness/context/index/semantic_index.json");
        if !path.is_file() {
            return Ok(None);
        }
        let content = fs::read_to_string(&path)?;
        let index: Self = serde_json::from_str(&content)?;
        Ok(Some(index))
    }

    /// Search symbols matching query and optional crate/kind filters.
    ///
    /// The query is split into identifier parts and matched against symbol
    /// names, file paths, signatures, and doc summaries. Name matches weigh
    /// most, then paths, then signatures and docs. A whole-query exact name
    /// match always wins. Deterministic ties prefer public, shorter, then
    /// lexicographically smaller names.
    pub fn search(&self, query: &str, limit: usize) -> Vec<&SemanticSymbol> {
        let terms = text::query_terms(query);
        if terms.is_empty() {
            return Vec::new();
        }
        let exact = query.trim().to_lowercase();
        let mut matches: Vec<(u32, &SemanticSymbol)> = self
            .symbols
            .iter()
            .filter_map(|symbol| {
                let name = text::index_terms(&symbol.name);
                let path = text::index_terms(&symbol.file_path);
                let signature = text::index_terms(&symbol.signature);
                let doc = symbol
                    .doc_summary
                    .as_deref()
                    .map(text::index_terms)
                    .unwrap_or_default();
                let mut score = 0_u32;
                for term in &terms {
                    if name.iter().any(|part| part == term) {
                        score += 5;
                    } else if name.iter().any(|part| part.starts_with(term.as_str())) {
                        score += 3;
                    }
                    if path.iter().any(|part| part == term) {
                        score += 2;
                    }
                    if signature.iter().any(|part| part == term) {
                        score += 1;
                    }
                    if doc.iter().any(|part| part == term) {
                        score += 1;
                    }
                }
                if symbol.name.to_lowercase() == exact {
                    score += 100;
                }
                (score > 0).then_some((score, symbol))
            })
            .collect();

        matches.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| b.1.is_public.cmp(&a.1.is_public))
                .then_with(|| a.1.name.len().cmp(&b.1.name.len()))
                .then_with(|| a.1.name.cmp(&b.1.name))
                .then_with(|| a.1.file_path.cmp(&b.1.file_path))
                .then_with(|| a.1.line_start.cmp(&b.1.line_start))
        });

        matches.into_iter().take(limit).map(|(_, s)| s).collect()
    }

    /// Get symbols grouped by crate.
    pub fn symbols_by_crate(&self) -> BTreeMap<String, Vec<&SemanticSymbol>> {
        let mut map: BTreeMap<String, Vec<&SemanticSymbol>> = BTreeMap::new();
        for sym in &self.symbols {
            map.entry(sym.crate_name.clone()).or_default().push(sym);
        }
        map
    }
}

/// Index the entire workspace Rust code deterministically.
pub fn build_semantic_index(root: &Path) -> Result<SemanticIndex> {
    let root = root.canonicalize()?;
    let mut symbols = Vec::new();
    let mut file_count = 0;
    let crates = discover_workspace_crates(&root)?;

    let crate_count = crates.len();

    // 2. Scan each crate's .rs files
    for (crate_name, crate_path) in &crates {
        let mut rs_files = Vec::new();
        collect_rs_files(crate_path, &mut rs_files)?;

        for file_path in rs_files {
            file_count += 1;
            let rel_path = file_path
                .strip_prefix(&root)
                .unwrap_or(&file_path)
                .to_string_lossy()
                .replace('\\', "/");

            let content = match fs::read_to_string(&file_path) {
                Ok(c) => c,
                Err(_) => continue,
            };

            parse_rust_file(&content, crate_name, &rel_path, &mut symbols);
        }
    }

    let index = SemanticIndex {
        version: 1,
        generated_at: crate::store::now_rfc3339(),
        crate_count,
        file_count,
        symbol_count: symbols.len(),
        symbols,
    };

    index.save(&root)?;
    Ok(index)
}
