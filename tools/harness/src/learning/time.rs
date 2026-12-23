//! Small time helpers shared by curation and retrieval.

/// Whole days between two RFC 3339 timestamps, when both parse.
pub(super) fn age_days(timestamp: &str, now: &str) -> Option<i64> {
    let then = crate::store::parse_timestamp(timestamp)?;
    let now = crate::store::parse_timestamp(now)?;
    Some((now.as_second() - then.as_second()) / 86_400)
}
