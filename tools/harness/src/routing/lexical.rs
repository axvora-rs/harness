//! Dependency-free BM25 lexical retrieval over bounded resource metadata.
//!
//! The same index ranks skills, MCP tools, documents, and knowledge, so every
//! resource kind is retrieved with identical, reproducible semantics. It is a
//! first-stage retriever only: callers apply authorization before building the
//! candidate set and may rerank afterwards.

use std::collections::BTreeMap;

use crate::context::text::{index_terms, query_terms};

const K1: f64 = 1.2;
const B: f64 = 0.75;

#[derive(Clone, Debug)]
struct Document {
    id: String,
    length: usize,
    frequencies: BTreeMap<String, usize>,
}

/// An immutable BM25 index keyed by caller-supplied stable ids.
#[derive(Clone, Debug, Default)]
pub struct Bm25 {
    documents: Vec<Document>,
    document_frequency: BTreeMap<String, usize>,
    average_length: f64,
}

impl Bm25 {
    /// Build an index from `(id, searchable text)` pairs. Duplicate ids keep
    /// the first occurrence so callers cannot be shadowed by a later entry.
    pub fn build<I>(documents: I) -> Self
    where
        I: IntoIterator<Item = (String, String)>,
    {
        let mut index = Self::default();
        let mut seen = std::collections::BTreeSet::new();
        for (id, text) in documents {
            if !seen.insert(id.clone()) {
                continue;
            }
            let terms = index_terms(&text);
            if terms.is_empty() {
                continue;
            }
            let mut frequencies = BTreeMap::new();
            for term in &terms {
                *frequencies.entry(term.clone()).or_insert(0) += 1;
            }
            for term in frequencies.keys() {
                *index.document_frequency.entry(term.clone()).or_insert(0) += 1;
            }
            index.documents.push(Document {
                id,
                length: terms.len(),
                frequencies,
            });
        }
        let total: usize = index.documents.iter().map(|doc| doc.length).sum();
        index.average_length = if index.documents.is_empty() {
            0.0
        } else {
            total as f64 / index.documents.len() as f64
        };
        index
    }

    /// Number of indexed documents.
    #[must_use]
    pub fn len(&self) -> usize {
        self.documents.len()
    }

    /// Whether the index holds no documents.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.documents.is_empty()
    }

    /// BM25 score per document id for `query`. Documents with no matching term
    /// are omitted, so an empty result is an honest "no lexical match".
    #[must_use]
    pub fn scores(&self, query: &str) -> BTreeMap<String, f64> {
        let terms = query_terms(query);
        if terms.is_empty() || self.documents.is_empty() {
            return BTreeMap::new();
        }
        let total = self.documents.len() as f64;
        let mut scores = BTreeMap::new();
        for document in &self.documents {
            let mut score = 0.0;
            for term in &terms {
                let Some(frequency) = document.frequencies.get(term) else {
                    continue;
                };
                let df = self.document_frequency.get(term).copied().unwrap_or(0) as f64;
                let idf = (1.0 + (total - df + 0.5) / (df + 0.5)).ln();
                let frequency = *frequency as f64;
                let normalization =
                    1.0 - B + B * (document.length as f64 / self.average_length.max(f64::EPSILON));
                score += idf * (frequency * (K1 + 1.0)) / (frequency + K1 * normalization);
            }
            if score > 0.0 {
                scores.insert(document.id.clone(), score);
            }
        }
        scores
    }

    /// Ids ordered by descending score, ties broken by id.
    #[must_use]
    pub fn ranked(&self, query: &str) -> Vec<(String, f64)> {
        let mut ranked: Vec<(String, f64)> = self.scores(query).into_iter().collect();
        ranked.sort_by(|left, right| {
            right
                .1
                .total_cmp(&left.1)
                .then_with(|| left.0.cmp(&right.0))
        });
        ranked
    }
}

#[cfg(test)]
mod tests {
    use super::Bm25;

    #[test]
    fn identifier_styles_share_one_index() {
        let index = Bm25::build([(
            "mcp_tool:gh/create_issue".to_owned(),
            "createIssue create_issue".to_owned(),
        )]);
        assert!(
            index
                .scores("create issue")
                .contains_key("mcp_tool:gh/create_issue")
        );
        assert!(
            index
                .scores("createIssue")
                .contains_key("mcp_tool:gh/create_issue")
        );
    }

    #[test]
    fn bm25_prefers_matching_documents_and_is_deterministic() {
        let index = Bm25::build([
            (
                "mcp_tool:gh/create_issue".to_owned(),
                "create a github issue".to_owned(),
            ),
            (
                "mcp_tool:gh/list_issues".to_owned(),
                "list github issues".to_owned(),
            ),
            (
                "mcp_tool:db/query".to_owned(),
                "run a warehouse query".to_owned(),
            ),
        ]);
        let ranked = index.ranked("create github issue");
        assert_eq!(ranked[0].0, "mcp_tool:gh/create_issue");
        assert_eq!(ranked, index.ranked("create github issue"));
        assert!(!index.scores("unrelated").contains_key("mcp_tool:db/query"));
    }

    #[test]
    fn duplicate_ids_keep_the_first_document() {
        let index = Bm25::build([
            ("skill:a".to_owned(), "tenancy".to_owned()),
            ("skill:a".to_owned(), "unrelated".to_owned()),
        ]);
        assert_eq!(index.len(), 1);
        assert!(index.scores("tenancy").contains_key("skill:a"));
    }
}
