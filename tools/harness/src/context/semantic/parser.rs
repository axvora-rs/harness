//! Symbol extraction from Rust source text.

use super::{SemanticSymbol, SymbolKind};

pub(super) fn parse_rust_file(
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
