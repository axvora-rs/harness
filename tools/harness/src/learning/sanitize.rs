//! Bounded, deterministic sanitization before any learning record is
//! persisted. Removes secrets, personal identifiers, invisible/bidi control
//! characters, and over-long content. This is a safety net, not a license to
//! feed raw transcripts into the learning store.

use std::collections::BTreeSet;

use crate::error::{HarnessError, Result};

/// Result of sanitizing one field.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sanitized {
    pub text: String,
    pub redactions: u32,
    pub truncated: bool,
    pub dropped_chars: u64,
}

impl Sanitized {
    pub fn summary(&self) -> (u32, u32, u64) {
        (
            self.redactions,
            u32::from(self.truncated),
            self.dropped_chars,
        )
    }
}

const SECRET_KEYS: [&str; 12] = [
    "password",
    "passwd",
    "secret",
    "token",
    "api_key",
    "apikey",
    "api-key",
    "credential",
    "authorization",
    "private_key",
    "access_key",
    "client_secret",
];

const SECRET_PREFIXES: [&str; 8] = [
    "sk-",
    "ghp_",
    "github_pat_",
    "xoxb-",
    "xoxp-",
    "AKIA",
    "Bearer ",
    "Basic ",
];

/// Remove direction-changing and zero-width characters that can make a
/// document read differently to a human than to a model (Trojan Source).
pub fn strip_invisible(input: &str) -> String {
    input
        .chars()
        .filter(|ch| {
            !matches!(
                *ch,
                '\u{200b}'..='\u{200f}'
                    | '\u{202a}'..='\u{202e}'
                    | '\u{2066}'..='\u{2069}'
                    | '\u{feff}'
                    | '\u{e0000}'..='\u{e007f}'
                    | '\u{0000}'..='\u{0008}'
                    | '\u{000b}'..='\u{001f}'
                    | '\u{007f}'
            )
        })
        .collect()
}

/// Sanitize free text and enforce a character bound.
pub fn sanitize_text(input: &str, max_chars: usize) -> Sanitized {
    let normalized = input.replace("\r\n", "\n").replace('\r', "\n");
    let mut output = String::new();
    let mut redactions = 0_u32;
    let mut in_private_key = false;

    for line in normalized.lines() {
        let line = strip_invisible(line);
        let trimmed = line.trim();
        if in_private_key {
            redactions = redactions.saturating_add(1);
            if trimmed.contains("END") && trimmed.contains("PRIVATE KEY") {
                in_private_key = false;
            }
            continue;
        }
        if trimmed.contains("BEGIN") && trimmed.contains("PRIVATE KEY") {
            in_private_key = true;
            redactions = redactions.saturating_add(1);
            output.push_str("[REDACTED:private_key]\n");
            continue;
        }
        let (line, count) = redact_line(&line);
        redactions = redactions.saturating_add(count);
        output.push_str(&line);
        output.push('\n');
    }

    let trimmed_len = output.trim_end().chars().count();
    let total = output.chars().count();
    let mut result = Sanitized {
        text: output,
        redactions,
        truncated: false,
        dropped_chars: 0,
    };
    if trimmed_len > max_chars {
        let kept: String = result.text.chars().take(max_chars).collect();
        result.text = format!("{}\n...[truncated]", kept.trim_end());
        result.truncated = true;
        result.dropped_chars = (trimmed_len - max_chars) as u64;
    } else if total > trimmed_len {
        result.text.truncate(
            result
                .text
                .char_indices()
                .nth(trimmed_len)
                .map(|(index, _)| index)
                .unwrap_or(result.text.len()),
        );
    }
    result
}

fn redact_line(line: &str) -> (String, u32) {
    let mut redactions = 0_u32;
    let mut value = line.to_owned();

    for prefix in SECRET_PREFIXES {
        let (next, count) = redact_prefixed(&value, prefix);
        value = next;
        redactions = redactions.saturating_add(count);
    }

    if let Some((key, separator)) = split_assignment(&value) {
        let lowered = key.to_ascii_lowercase();
        if SECRET_KEYS.iter().any(|secret| lowered.contains(secret)) {
            let replacement = format!("{key}{separator}[REDACTED]");
            if replacement != value {
                value = replacement;
                redactions = redactions.saturating_add(1);
            }
        }
    }

    let (next, count) = redact_emails(&value);
    value = next;
    redactions = redactions.saturating_add(count);

    let (value, paths) = redact_home_paths(&value);
    (value, redactions.saturating_add(paths))
}

fn is_secret_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.')
}

fn redact_prefixed(line: &str, prefix: &str) -> (String, u32) {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    let mut count = 0_u32;
    while let Some(index) = rest.find(prefix) {
        out.push_str(&rest[..index]);
        out.push_str(prefix);
        let after = &rest[index + prefix.len()..];
        let secret_len = after.chars().take_while(|ch| is_secret_char(*ch)).count();
        if secret_len >= 8 {
            out.push_str("[REDACTED]");
            count = count.saturating_add(1);
        }
        let consumed = after
            .char_indices()
            .nth(secret_len)
            .map(|(offset, _)| offset)
            .unwrap_or(after.len());
        rest = &after[consumed..];
    }
    out.push_str(rest);
    (out, count)
}

fn split_assignment(line: &str) -> Option<(&str, &str)> {
    let separator = line.find('=').or_else(|| line.find(':'))?;
    let (key, tail) = line.split_at(separator);
    let separator = &tail[..1];
    let value = tail[1..].trim();
    if key.trim().is_empty() || value.is_empty() {
        return None;
    }
    Some((key.trim_end(), separator))
}

fn redact_emails(line: &str) -> (String, u32) {
    let mut out = String::with_capacity(line.len());
    let mut count = 0_u32;
    for token in line.split_inclusive(char::is_whitespace) {
        let trimmed = token.trim_end();
        let looks_like_email = trimmed
            .rsplit_once('@')
            .is_some_and(|(local, domain)| looks_like_email(local, domain));
        if looks_like_email {
            out.push_str("[REDACTED:email]");
            out.push_str(&token[trimmed.len()..]);
            count = count.saturating_add(1);
        } else {
            out.push_str(token);
        }
    }
    (out, count)
}

fn looks_like_email(local: &str, domain: &str) -> bool {
    if local.is_empty() || !domain.contains('.') || domain.chars().any(char::is_whitespace) {
        return false;
    }
    domain
        .rsplit('.')
        .next()
        .is_some_and(|tld| tld.len() >= 2 && tld.chars().all(|ch| ch.is_ascii_alphabetic()))
}

fn redact_home_paths(line: &str) -> (String, u32) {
    let mut value = line.to_owned();
    let mut count = 0_u32;
    for root in ["/Users/", "/home/"] {
        while let Some(index) = value.find(root) {
            let after = &value[index + root.len()..];
            let segment_len = after
                .chars()
                .take_while(|ch| *ch != '/' && !ch.is_whitespace())
                .count();
            if segment_len == 0 {
                break;
            }
            let end = index
                + root.len()
                + after
                    .char_indices()
                    .nth(segment_len)
                    .map(|(offset, _)| offset)
                    .unwrap_or(after.len());
            value.replace_range(index..end, "~");
            count = count.saturating_add(1);
        }
    }
    (value, count)
}

/// Sanitize and enforce a hard bound, refusing silent truncation.
pub fn sanitize_bounded(input: &str, max: usize, field: &str) -> Result<String> {
    let sanitized = sanitize_text(input, max);
    if sanitized.truncated {
        return Err(HarnessError::Usage(format!(
            "{field} exceeds the {max}-character bound; shorten it"
        )));
    }
    Ok(sanitized.text.trim().to_owned())
}

/// Lowercase alphanumeric tokens, used for deterministic similarity and
/// retrieval ranking.
pub fn tokens(input: &str) -> BTreeSet<String> {
    const STOPWORDS: [&str; 18] = [
        "a", "an", "and", "are", "as", "at", "be", "by", "for", "from", "in", "is", "of", "on",
        "or", "that", "the", "to",
    ];
    input
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|token| token.len() > 1)
        .map(str::to_ascii_lowercase)
        .filter(|token| !STOPWORDS.contains(&token.as_str()))
        .collect()
}

/// Jaccard similarity of two token sets, in `0.0..=1.0`.
pub fn similarity(left: &BTreeSet<String>, right: &BTreeSet<String>) -> f32 {
    if left.is_empty() || right.is_empty() {
        return 0.0;
    }
    let intersection = left.intersection(right).count() as f32;
    let union = left.union(right).count() as f32;
    if union == 0.0 {
        0.0
    } else {
        intersection / union
    }
}

/// Stable canonical form for fingerprints: sorted tokens joined by spaces.
pub fn canonical(input: &str) -> String {
    input
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_redacted() {
        let input =
            "password=hunter2\nAPI_KEY: sk-abcdefghijklmnop\nauthorization: Bearer abcdefghijkl\n";
        let out = sanitize_text(input, 4096);
        assert!(!out.text.contains("hunter2"));
        assert!(!out.text.contains("abcdefghijklmnop"));
        assert!(!out.text.contains("abcdefghijkl"));
        assert!(out.redactions >= 3);
    }

    #[test]
    fn private_keys_and_emails_are_removed() {
        let input = "contact me at dev@example.com\n-----BEGIN RSA PRIVATE KEY-----\nMIIEsecret\n-----END RSA PRIVATE KEY-----\n";
        let out = sanitize_text(input, 4096);
        assert!(!out.text.contains("dev@example.com"));
        assert!(!out.text.contains("MIIEsecret"));
        assert!(out.text.contains("[REDACTED:private_key]"));
    }

    #[test]
    fn package_versions_are_not_mistaken_for_email() {
        let out = sanitize_text("axvora-core@0.2 breaking contract change", 4096);
        assert_eq!(out.redactions, 0);
        assert!(out.text.contains("axvora-core@0.2"));
    }

    #[test]
    fn bidi_controls_are_stripped() {
        let out = sanitize_text("safe\u{202e}txet\u{200b}", 4096);
        assert_eq!(out.text.trim(), "safetxet");
    }

    #[test]
    fn long_fields_are_bounded() {
        let out = sanitize_text(&"x".repeat(100), 10);
        assert!(out.truncated);
        assert!(out.text.chars().count() < 40);
        assert_eq!(out.dropped_chars, 90);
    }

    #[test]
    fn home_paths_lose_the_user_segment() {
        let out = sanitize_text("/Users/alice/dev/project and /home/bob/x", 4096);
        assert!(!out.text.contains("alice"));
        assert!(!out.text.contains("bob"));
        assert!(out.text.contains("~/dev/project"));
    }

    #[test]
    fn similarity_is_symmetric_and_bounded() {
        let left = tokens("retry the http client on timeout");
        let right = tokens("http client retry after timeout");
        let score = similarity(&left, &right);
        assert!(score > 0.5 && score <= 1.0);
        assert_eq!(score, similarity(&right, &left));
        assert_eq!(similarity(&left, &BTreeSet::new()), 0.0);
    }
}
