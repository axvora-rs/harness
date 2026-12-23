//! Typed harness errors with stable process exit codes.

use std::fmt;
use std::io;

/// Harness failure.
#[derive(Debug)]
pub enum HarnessError {
    Io(io::Error),
    Json(serde_json::Error),
    Toml(toml::de::Error),
    TomlSer(toml::ser::Error),
    Config(String),
    State(String),
    LockTimeout(u64),
    Usage(String),
    Gate(String),
    Blocked(String),
    Refused(String),
    Budget(String),
}

impl fmt::Display for HarnessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "io error: {error}"),
            Self::Json(error) => write!(f, "json error: {error}"),
            Self::Toml(error) => write!(f, "toml error: {error}"),
            Self::TomlSer(error) => write!(f, "toml encode error: {error}"),
            Self::Config(message) => write!(f, "configuration error: {message}"),
            Self::State(message) => write!(f, "state error: {message}"),
            Self::LockTimeout(ms) => write!(f, "could not acquire the harness lock within {ms} ms"),
            Self::Usage(message) => write!(f, "usage error: {message}"),
            Self::Gate(message) => write!(f, "quality gate failed: {message}"),
            Self::Blocked(message) => write!(f, "blocked: {message}"),
            Self::Refused(message) => write!(f, "verification refused: {message}"),
            Self::Budget(message) => write!(f, "execution budget: {message}"),
        }
    }
}

impl std::error::Error for HarnessError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Json(error) => Some(error),
            Self::Toml(error) => Some(error),
            Self::TomlSer(error) => Some(error),
            _ => None,
        }
    }
}

impl From<crate::agents::RuntimeError> for HarnessError {
    fn from(error: crate::agents::RuntimeError) -> Self {
        use crate::agents::RuntimeError;
        // Keep HarnessError SemVer-compatible with 0.2.0 by mapping into
        // existing variants. Pre-execution failures are Refused; ambiguous
        // runtime failures stay in State so callers can treat them cautiously.
        let conclusive = matches!(
            &error,
            RuntimeError::UnsupportedRuntimeKind(_)
                | RuntimeError::UnsupportedProvider(_)
                | RuntimeError::UnauthorizedProvider(_)
                | RuntimeError::DataClassificationDenied { .. }
                | RuntimeError::UnsupportedCapability(_)
                | RuntimeError::DiscoveryUnsupported(_)
                | RuntimeError::DiscoveryFailed(_)
                | RuntimeError::HealthUnavailable(_)
                | RuntimeError::InvalidConfiguration(_)
                | RuntimeError::InvalidRequest(_)
        );
        let message = format!("agent runtime: {error}");
        if conclusive {
            Self::Refused(message)
        } else {
            Self::State(message)
        }
    }
}

impl HarnessError {
    /// Stable exit code contract documented in `docs/harness/quickstart.md`.
    pub fn exit_code(&self) -> i32 {
        match self {
            Self::Usage(_) | Self::Config(_) => 2,
            Self::Blocked(_) | Self::Budget(_) => 3,
            Self::Refused(_) => 4,
            _ => 1,
        }
    }
}

impl From<io::Error> for HarnessError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<serde_json::Error> for HarnessError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

impl From<toml::de::Error> for HarnessError {
    fn from(error: toml::de::Error) -> Self {
        Self::Toml(error)
    }
}

impl From<toml::ser::Error> for HarnessError {
    fn from(error: toml::ser::Error) -> Self {
        Self::TomlSer(error)
    }
}

/// Harness result alias.
pub type Result<T> = std::result::Result<T, HarnessError>;
