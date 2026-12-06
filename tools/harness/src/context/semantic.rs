//! Rust-native semantic code indexer.
//!
//! Extracts crates, modules, structs, enums, traits, implementations,
//! functions, methods, visibility boundaries, feature gates, and tests across
//! the AXVORA workspace.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::Result;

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
    pub fn search(&self, query: &str, limit: usize) -> Vec<&SemanticSymbol> {
        let q = query.to_lowercase();
        let mut matches: Vec<_> = self
            .symbols
            .iter()
            .filter(|s| {
                s.name.to_lowercase().contains(&q) || s.signature.to_lowercase().contains(&q)
            })
            .collect();

        matches.sort_by_key(|s| {
            let exact = if s.name.to_lowercase() == q { 0 } else { 1 };
            let is_pub = if s.is_public { 0 } else { 1 };
            (exact, is_pub, s.name.len())
        });

        matches.into_iter().take(limit).collect()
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

fn discover_workspace_crates(root: &Path) -> Result<BTreeMap<String, PathBuf>> {
    let workspace_manifest = root.join("Cargo.toml");
    if !workspace_manifest.is_file() {
        return discover_conventional_crates(root);
    }

    let output = Command::new("cargo")
        .args([
            "metadata",
            "--offline",
            "--locked",
            "--no-deps",
            "--format-version",
            "1",
            "--manifest-path",
        ])
        .arg(&workspace_manifest)
        .output()?;
    if !output.status.success() {
        return Err(crate::error::HarnessError::Config(format!(
            "cargo metadata failed while indexing {}: {}",
            workspace_manifest.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let metadata: Value = serde_json::from_slice(&output.stdout)?;
    let workspace_root = root.canonicalize()?;
    let members: std::collections::BTreeSet<_> = metadata
        .get("workspace_members")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            crate::error::HarnessError::Config(
                "cargo metadata omitted workspace_members".to_owned(),
            )
        })?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let packages = metadata
        .get("packages")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            crate::error::HarnessError::Config("cargo metadata omitted packages".to_owned())
        })?;
    let mut crates = BTreeMap::new();
    for package in packages {
        let id = package.get("id").and_then(Value::as_str).ok_or_else(|| {
            crate::error::HarnessError::Config("cargo metadata package has no id".to_owned())
        })?;
        if !members.contains(id) {
            continue;
        }
        let name = package.get("name").and_then(Value::as_str).ok_or_else(|| {
            crate::error::HarnessError::Config("cargo metadata package has no name".to_owned())
        })?;
        let manifest = package
            .get("manifest_path")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                crate::error::HarnessError::Config(format!(
                    "cargo metadata package {name} has no manifest_path"
                ))
            })?;
        let manifest = PathBuf::from(manifest).canonicalize()?;
        if !manifest.starts_with(&workspace_root) {
            return Err(crate::error::HarnessError::Config(format!(
                "workspace package {name} resolves outside repository root"
            )));
        }
        let crate_root = manifest.parent().ok_or_else(|| {
            crate::error::HarnessError::Config(format!(
                "workspace package {name} has no manifest parent"
            ))
        })?;
        if crates
            .insert(name.to_owned(), crate_root.to_path_buf())
            .is_some()
        {
            return Err(crate::error::HarnessError::Config(format!(
                "duplicate package name in workspace metadata: {name}"
            )));
        }
    }
    Ok(crates)
}

fn discover_conventional_crates(root: &Path) -> Result<BTreeMap<String, PathBuf>> {
    let mut crates = BTreeMap::new();
    for directory in ["crates", "apps", "tools"] {
        let parent = root.join(directory);
        if !parent.is_dir() {
            continue;
        }
        for entry in fs::read_dir(parent)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() && path.join("Cargo.toml").is_file() {
                let crate_name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string();
                crates.insert(crate_name, path);
            }
        }
    }
    Ok(crates)
}

fn collect_rs_files(dir: &Path, list: &mut Vec<PathBuf>) -> Result<()> {
    if dir
        .file_name()
        .is_some_and(|n| n == "target" || n == ".git")
    {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_rs_files(&path, list)?;
        } else if path.extension().is_some_and(|e| e == "rs") {
            list.push(path);
        }
    }
    Ok(())
}

fn parse_rust_file(
    content: &str,
    crate_name: &str,
    file_path: &str,
    symbols: &mut Vec<SemanticSymbol>,
) {
    let lines: Vec<&str> = content.lines().collect();
    let mut current_doc = Vec::new();
    let mut current_cfg = None;

    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim();

        if trimmed.starts_with("///") || trimmed.starts_with("//!") {
            let doc_line = trimmed
                .trim_start_matches("///")
                .trim_start_matches("//!")
                .trim();
            if current_doc.is_empty() && !doc_line.is_empty() {
                current_doc.push(doc_line.to_string());
            }
            continue;
        }

        if trimmed.starts_with("#[cfg(") {
            current_cfg = Some(trimmed.to_string());
            continue;
        }

        let is_test = trimmed.starts_with("#[test]") || trimmed.starts_with("#[tokio::test]");
        // Only unrestricted `pub` items are part of the crate's public API.
        // Restricted forms such as `pub(crate)`, `pub(super)`, and `pub(in path)`
        // remain visible to the index but are not exported contracts.
        let is_pub = trimmed.starts_with("pub ");

        // Identify item declaration
        let kind = if is_test {
            Some(SymbolKind::Test)
        } else if trimmed.contains("struct ") && !trimmed.starts_with("//") {
            Some(SymbolKind::Struct)
        } else if trimmed.contains("enum ") && !trimmed.starts_with("//") {
            Some(SymbolKind::Enum)
        } else if trimmed.contains("trait ") && !trimmed.starts_with("//") {
            Some(SymbolKind::Trait)
        } else if trimmed.starts_with("impl ") || trimmed.starts_with("pub impl ") {
            Some(SymbolKind::Impl)
        } else if trimmed.contains("fn ") && !trimmed.starts_with("//") {
            if trimmed.contains("pub fn ") || trimmed.contains("pub(crate) fn ") || is_test {
                Some(SymbolKind::Function)
            } else {
                Some(SymbolKind::Method)
            }
        } else if trimmed.starts_with("pub const ") {
            Some(SymbolKind::Constant)
        } else if trimmed.starts_with("pub type ") {
            Some(SymbolKind::TypeAlias)
        } else if trimmed.starts_with("pub mod ") || trimmed.starts_with("mod ") {
            Some(SymbolKind::Module)
        } else {
            None
        };

        if let Some(kind) = kind {
            let name = extract_symbol_name(trimmed, kind);
            if !name.is_empty() {
                let doc_summary = if current_doc.is_empty() {
                    None
                } else {
                    Some(current_doc.join(" "))
                };

                let line_num = idx + 1;
                symbols.push(SemanticSymbol {
                    name,
                    kind,
                    crate_name: crate_name.to_string(),
                    file_path: file_path.to_string(),
                    line_start: line_num,
                    line_end: line_num,
                    signature: trimmed.to_string(),
                    is_public: is_pub,
                    feature_gate: current_cfg.clone(),
                    doc_summary,
                    dependencies: Vec::new(),
                });
            }
            current_doc.clear();
            current_cfg = None;
        } else if !trimmed.is_empty() && !trimmed.starts_with('#') {
            current_doc.clear();
            current_cfg = None;
        }
    }
}

fn extract_symbol_name(line: &str, kind: SymbolKind) -> String {
    let clean = line
        .replace("pub ", "")
        .replace("pub(crate) ", "")
        .replace("async ", "");
    let parts: Vec<&str> = clean.split_whitespace().collect();

    match kind {
        SymbolKind::Struct => parts
            .iter()
            .position(|&p| p == "struct")
            .and_then(|i| parts.get(i + 1))
            .map(|s| s.trim_end_matches(['{', ';', '<', '(']).to_string())
            .unwrap_or_default(),
        SymbolKind::Enum => parts
            .iter()
            .position(|&p| p == "enum")
            .and_then(|i| parts.get(i + 1))
            .map(|s| s.trim_end_matches(['{', '<']).to_string())
            .unwrap_or_default(),
        SymbolKind::Trait => parts
            .iter()
            .position(|&p| p == "trait")
            .and_then(|i| parts.get(i + 1))
            .map(|s| s.trim_end_matches(['{', ':', '<']).to_string())
            .unwrap_or_default(),
        SymbolKind::Impl => {
            // e.g. "impl Trait for Type" or "impl Type"
            clean
                .trim_start_matches("impl ")
                .trim_end_matches('{')
                .trim()
                .to_string()
        }
        SymbolKind::Function | SymbolKind::Method | SymbolKind::Test => parts
            .iter()
            .position(|&p| p == "fn")
            .and_then(|i| parts.get(i + 1))
            .map(|s| s.split('(').next().unwrap_or(s).to_string())
            .unwrap_or_default(),
        SymbolKind::Constant => parts
            .iter()
            .position(|&p| p == "const")
            .and_then(|i| parts.get(i + 1))
            .map(|s| s.trim_end_matches(':').to_string())
            .unwrap_or_default(),
        SymbolKind::TypeAlias => parts
            .iter()
            .position(|&p| p == "type")
            .and_then(|i| parts.get(i + 1))
            .map(|s| s.trim_end_matches(['=', '<', ';']).to_string())
            .unwrap_or_default(),
        SymbolKind::Module => parts
            .iter()
            .position(|&p| p == "mod")
            .and_then(|i| parts.get(i + 1))
            .map(|s| s.trim_end_matches(';').to_string())
            .unwrap_or_default(),
        _ => String::new(),
    }
}
