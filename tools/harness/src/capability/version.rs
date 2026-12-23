//! Minimal semantic version parsing for capability discovery.
//!
//! Capabilities declare `since`/`until` AXVORA versions. Only the numeric
//! `MAJOR.MINOR.PATCH` core participates in ordering; a leading `v` and any
//! `-prerelease`/`+build` suffix are tolerated and ignored.

use std::fmt;

/// A parsed `MAJOR.MINOR.PATCH` version.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Version {
    major: u64,
    minor: u64,
    patch: u64,
}

impl Version {
    /// Parse a version string, returning `None` for malformed input.
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        let trimmed = trimmed.strip_prefix('v').unwrap_or(trimmed);
        let core = trimmed.split(['-', '+']).next()?;
        let mut parts = core.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next()?.parse().ok()?;
        let patch = parts.next()?.parse().ok()?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
        })
    }
}

impl fmt::Display for Version {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::Version;

    #[test]
    fn parses_and_orders_numeric_cores() {
        let early = Version::parse("0.1.0").expect("valid");
        let later = Version::parse("v0.2.0-rc1").expect("valid");
        assert!(early < later);
        assert_eq!(later.to_string(), "0.2.0");
    }

    #[test]
    fn rejects_malformed_versions() {
        for raw in ["", "1", "1.2", "1.2.x", "1.2.3.4", "v"] {
            assert!(Version::parse(raw).is_none(), "{raw} should be rejected");
        }
    }
}
