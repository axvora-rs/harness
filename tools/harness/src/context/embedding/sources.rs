//! Embeddable text derived from the code and documentation indexes.

use std::collections::BTreeSet;

use super::EmbeddingKey;
use crate::context::doc_index::DocIndex;
use crate::context::semantic::{SemanticIndex, SemanticSymbol, SymbolKind};

/// Text to embed for one retrieval unit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmbeddingSource {
    pub source: String,
    pub title: String,
    pub line_start: usize,
    pub text: String,
}

impl EmbeddingSource {
    /// Identity shared with [`EmbeddingEntry`](super::EmbeddingEntry).
    pub fn key(&self) -> EmbeddingKey {
        (self.source.clone(), self.title.clone(), self.line_start)
    }
}

/// Collect embeddable text from the code and documentation indexes.
///
/// Symbol text keeps the name, kind, signature, and doc summary; documentation
/// text is truncated to `max_chars` so one long section cannot monopolize a
/// request. Duplicate identities keep their first occurrence.
pub fn embedding_sources(
    semantic: Option<&SemanticIndex>,
    docs: Option<&DocIndex>,
    max_chars: usize,
) -> Vec<EmbeddingSource> {
    let mut seen = BTreeSet::new();
    let mut sources = Vec::new();
    if let Some(semantic) = semantic {
        for symbol in &semantic.symbols {
            push_source(
                &mut sources,
                &mut seen,
                EmbeddingSource {
                    source: symbol.file_path.clone(),
                    title: symbol.name.clone(),
                    line_start: symbol.line_start,
                    text: truncate(&symbol_text(symbol), max_chars),
                },
            );
        }
    }
    if let Some(docs) = docs {
        for section in &docs.sections {
            let text = format!("{}\n{}", section.heading, section.content);
            push_source(
                &mut sources,
                &mut seen,
                EmbeddingSource {
                    source: section.file_path.clone(),
                    title: section.heading.clone(),
                    line_start: section.line_start,
                    text: truncate(&text, max_chars),
                },
            );
        }
    }
    sources
}

fn symbol_text(symbol: &SemanticSymbol) -> String {
    let mut text = format!(
        "{} {} {}",
        symbol.kind.as_str(),
        symbol.name,
        symbol.crate_name
    );
    if !symbol.signature.is_empty() {
        text.push('\n');
        text.push_str(&symbol.signature);
    }
    if let Some(summary) = &symbol.doc_summary {
        text.push('\n');
        text.push_str(summary);
    }
    if symbol.kind == SymbolKind::Test {
        text.push_str("\ntest");
    }
    text
}

fn push_source(
    sources: &mut Vec<EmbeddingSource>,
    seen: &mut BTreeSet<EmbeddingKey>,
    source: EmbeddingSource,
) {
    if source.text.trim().is_empty() || !seen.insert(source.key()) {
        return;
    }
    sources.push(source);
}

fn truncate(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    text.chars().take(max_chars).collect()
}
