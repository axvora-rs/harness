//! Validated, open identifiers for runtimes, agents, and models.
//!
//! The domain is open: new runtimes, agents, and models are configuration
//! values, never enum variants that require a source change. Every identifier
//! is bounded and restricted to a printable ASCII subset before it can reach a
//! subprocess argument or a filesystem path.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Maximum accepted identifier length in bytes.
pub const MAX_ID_BYTES: usize = 128;

/// Why an identifier was rejected. Messages never echo the rejected value.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IdError {
    Empty,
    TooLong { max: usize },
    InvalidCharacter,
    MissingSeparator,
}

impl fmt::Display for IdError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => formatter.write_str("identifier is empty"),
            Self::TooLong { max } => write!(formatter, "identifier exceeds {max} bytes"),
            Self::InvalidCharacter => {
                formatter.write_str("identifier contains an invalid character")
            }
            Self::MissingSeparator => {
                formatter.write_str("model identifier must be provider/model")
            }
        }
    }
}

impl std::error::Error for IdError {}

fn valid_component(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

fn validate_id(value: &str) -> Result<(), IdError> {
    if value.is_empty() {
        return Err(IdError::Empty);
    }
    if value.len() > MAX_ID_BYTES {
        return Err(IdError::TooLong { max: MAX_ID_BYTES });
    }
    if !value
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
    {
        return Err(IdError::InvalidCharacter);
    }
    Ok(())
}

macro_rules! id_type {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name(String);

        impl $name {
            /// Validate and construct the identifier.
            pub fn new(value: impl Into<String>) -> Result<Self, IdError> {
                let value = value.into();
                validate_id(&value)?;
                Ok(Self(value))
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(&self.0)
            }
        }

        impl TryFrom<String> for $name {
            type Error = IdError;

            fn try_from(value: String) -> Result<Self, Self::Error> {
                Self::new(value)
            }
        }

        impl From<$name> for String {
            fn from(value: $name) -> Self {
                value.0
            }
        }

        impl std::borrow::Borrow<str> for $name {
            fn borrow(&self) -> &str {
                &self.0
            }
        }
    };
}

id_type!(RuntimeId, "Identifier of one configured agent runtime.");
id_type!(AgentId, "Identifier of one configured agent.");
id_type!(ModelAlias, "Alias that names a configured model.");

/// Exact runtime model identifier in `provider/model` form.
#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct ModelId(String);

impl ModelId {
    pub fn new(value: impl Into<String>) -> Result<Self, IdError> {
        let value = value.into();
        if value.is_empty() {
            return Err(IdError::Empty);
        }
        if value.len() > MAX_ID_BYTES {
            return Err(IdError::TooLong { max: MAX_ID_BYTES });
        }
        let Some((provider, model)) = value.split_once('/') else {
            return Err(IdError::MissingSeparator);
        };
        if !valid_component(provider) || model.split('/').any(|part| part.is_empty()) {
            return Err(IdError::MissingSeparator);
        }
        if model.bytes().any(|byte| !byte.is_ascii_graphic()) {
            return Err(IdError::InvalidCharacter);
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Provider component (the text before the first `/`).
    pub fn provider(&self) -> &str {
        self.0
            .split_once('/')
            .map(|(provider, _)| provider)
            .unwrap_or("")
    }
}

impl fmt::Display for ModelId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl TryFrom<String> for ModelId {
    type Error = IdError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<ModelId> for String {
    fn from(value: ModelId) -> Self {
        value.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_configured_names_and_rejects_unsafe_ones() {
        assert!(RuntimeId::new("opencode").is_ok());
        assert!(AgentId::new("local-reviewer").is_ok());
        assert_eq!(RuntimeId::new(""), Err(IdError::Empty));
        assert_eq!(RuntimeId::new("a b"), Err(IdError::InvalidCharacter));
        assert_eq!(
            RuntimeId::new("x".repeat(MAX_ID_BYTES + 1)),
            Err(IdError::TooLong { max: MAX_ID_BYTES })
        );
    }

    #[test]
    fn model_ids_require_a_provider_component() {
        let model = ModelId::new("opencode/team/model-1").unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(model.provider(), "opencode");
        assert_eq!(
            ModelId::new("model-without-provider"),
            Err(IdError::MissingSeparator)
        );
        assert_eq!(ModelId::new("/model"), Err(IdError::MissingSeparator));
        assert_eq!(ModelId::new("provider/"), Err(IdError::MissingSeparator));
    }
}
