use jiff::Timestamp;
use sha2::{Digest, Sha256};

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

/// Current UTC timestamp in RFC 3339 format.
pub fn now_rfc3339() -> String {
    Timestamp::now().round(jiff::Unit::Second).map_or_else(
        |_| Timestamp::now().to_string(),
        |timestamp| timestamp.to_string(),
    )
}

/// Parse an RFC 3339 timestamp.
pub fn parse_timestamp(value: &str) -> Option<Timestamp> {
    value.parse().ok()
}

/// Compact UTC timestamp suitable for identifiers and file names.
pub fn compact_now() -> String {
    now_rfc3339()
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .collect()
}

/// RFC 3339 timestamp `seconds` in the future.
pub fn plus_seconds(seconds: u64) -> String {
    Timestamp::now()
        .checked_add(jiff::Span::new().seconds(seconds.min(i64::MAX as u64) as i64))
        .map_or_else(|_| now_rfc3339(), |timestamp| timestamp.to_string())
}

pub(super) fn is_expired(value: &str) -> bool {
    parse_timestamp(value).is_some_and(|timestamp| timestamp <= Timestamp::now())
}
