//! Deterministic text normalization shared by context retrievers.
//!
//! Queries and index labels are split on non-alphanumeric characters and on
//! identifier boundaries, so `HybridRetriever` matches `hybrid retriever` and
//! `tenant_scoped` matches `tenant scoped`. No stemming and no model calls: the
//! same input always produces the same terms.

/// English function words removed from natural-language queries.
///
/// Deliberately conservative: words that can appear in a symbol name or in a
/// compiler error (`from`, `without`, `expected`) are kept.
const STOPWORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "by", "do", "does", "for", "how", "in", "is", "it",
    "of", "on", "or", "that", "the", "this", "to", "was", "what", "when", "where", "which",
];

/// Split one token into lowercase identifier parts.
///
/// Boundaries are lower-to-upper (`widgetCache`), letter-to-digit
/// (`utf8`), digit-to-letter (`2nd`), and the end of an acronym
/// (`HTTPServer` -> `http`, `server`).
pub fn identifier_parts(token: &str) -> Vec<String> {
    let mut parts = Vec::new();
    for chunk in token.split(|c: char| !c.is_alphanumeric()) {
        if chunk.is_empty() {
            continue;
        }
        let chars: Vec<char> = chunk.chars().collect();
        let mut start = 0;
        for i in 1..chars.len() {
            let previous = chars[i - 1];
            let current = chars[i];
            let next = chars.get(i + 1).copied();
            let boundary = (previous.is_lowercase() && current.is_uppercase())
                || (previous.is_alphabetic() && current.is_ascii_digit())
                || (previous.is_ascii_digit() && current.is_alphabetic())
                || (previous.is_uppercase()
                    && current.is_uppercase()
                    && next.is_some_and(char::is_lowercase));
            if boundary {
                parts.push(chars[start..i].iter().collect::<String>().to_lowercase());
                start = i;
            }
        }
        parts.push(chars[start..].iter().collect::<String>().to_lowercase());
    }
    parts
}

/// Query terms: identifier parts of at least two characters, minus stopwords.
pub fn query_terms(query: &str) -> Vec<String> {
    identifier_parts(query)
        .into_iter()
        .filter(|term| term.chars().count() >= 2 && !STOPWORDS.contains(&term.as_str()))
        .collect()
}

/// Index terms: identifier parts of at least two characters, stopwords kept.
pub fn index_terms(text: &str) -> Vec<String> {
    identifier_parts(text)
        .into_iter()
        .filter(|term| term.chars().count() >= 2)
        .collect()
}

/// Deterministic retrieval intent used to route a query.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueryIntent {
    /// One identifier-like token, such as `HybridRetriever` or `E0308`.
    Symbol,
    /// A file path or a token ending in a known source extension.
    Path,
    /// Everything else, including multi-word natural language.
    NaturalLanguage,
}

const EXTENSIONS: &[&str] = &[
    ".rs", ".md", ".toml", ".json", ".yaml", ".yml", ".py", ".sh", ".ts", ".tsx", ".go",
];

/// Classify a query without a model call.
pub fn classify_query(query: &str) -> QueryIntent {
    let trimmed = query.trim();
    let lowered = trimmed.to_lowercase();
    if trimmed.contains(['/', '\\']) || EXTENSIONS.iter().any(|ext| lowered.ends_with(ext)) {
        return QueryIntent::Path;
    }
    let single = !trimmed.is_empty() && !trimmed.contains(char::is_whitespace);
    let identifier = trimmed
        .chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_')
        && trimmed
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | ':' | '<' | '>' | '&' | '\''))
        && (trimmed.contains('_')
            || trimmed.contains("::")
            || trimmed.chars().any(char::is_uppercase));
    if single && identifier {
        QueryIntent::Symbol
    } else {
        QueryIntent::NaturalLanguage
    }
}

/// Embeddings are only needed for conceptual queries; exact symbols, paths,
/// and error codes are served by the deterministic lexical indexes.
pub fn needs_embedding(query: &str) -> bool {
    matches!(classify_query(query), QueryIntent::NaturalLanguage)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_camel_case_acronyms_and_digits() {
        assert_eq!(identifier_parts("HybridRetriever"), ["hybrid", "retriever"]);
        assert_eq!(identifier_parts("HTTPServer"), ["http", "server"]);
        assert_eq!(identifier_parts("utf8_decode"), ["utf", "8", "decode"]);
        assert_eq!(identifier_parts("tenant-scoped"), ["tenant", "scoped"]);
    }

    #[test]
    fn query_terms_drop_stopwords_but_index_terms_keep_them() {
        let query = "how does the retriever combine results";
        assert_eq!(query_terms(query), ["retriever", "combine", "results"]);
        assert!(index_terms(query).contains(&"the".to_string()));
    }

    #[test]
    fn classifies_symbol_path_and_natural_language_queries() {
        for query in ["HybridRetriever", "fuse_embedding", "E0308", "axvora::core"] {
            assert_eq!(classify_query(query), QueryIntent::Symbol, "{query}");
        }
        for query in ["context/retrieval.rs", "docs/harness", "Cargo.toml"] {
            assert_eq!(classify_query(query), QueryIntent::Path, "{query}");
        }
        for query in [
            "how does the retriever combine results",
            "tenant migration",
            "expected Box found FabricMessage",
        ] {
            assert_eq!(
                classify_query(query),
                QueryIntent::NaturalLanguage,
                "{query}"
            );
        }
        assert!(needs_embedding("how does the retriever combine results"));
        assert!(!needs_embedding("HybridRetriever"));
        assert!(!needs_embedding("context/retrieval.rs"));
    }
}
