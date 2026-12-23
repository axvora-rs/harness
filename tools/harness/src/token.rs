//! Shared, dependency-free token estimation used by context budgeting and
//! learning retrieval accounting.

/// Conservative estimation of token count from UTF-8 source or documentation.
///
/// Models average ~3.7-4.0 characters per token on mixed Rust code and
/// Markdown. The hybrid estimate takes the larger of a character-based and a
/// word-based bound.
pub fn estimate_tokens(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    let chars = text.chars().count();
    let words = text.split_whitespace().count();
    let char_estimate = (chars as f64 / 3.8).ceil() as usize;
    let word_estimate = (words as f64 * 1.3).ceil() as usize;
    char_estimate.max(word_estimate).max(1)
}
