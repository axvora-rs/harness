//! Business domain: entities, invariants, and domain errors.

mod contract;
mod customer;

pub use contract::{Contract, ContractId, ContractStatus};
pub use customer::{Customer, CustomerId};

/// A violated business invariant.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DomainError {
    /// An identifier is empty, too long, or has unsupported characters.
    InvalidId(String),
    /// A display name is empty.
    EmptyName,
    /// A contract value must be positive.
    InvalidAmount,
}

impl std::fmt::Display for DomainError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidId(value) => write!(
                formatter,
                "invalid id '{value}': use lowercase letters, digits, '-' or '_' (max 64)"
            ),
            Self::EmptyName => write!(formatter, "name must not be empty"),
            Self::InvalidAmount => write!(formatter, "contract value must be greater than zero"),
        }
    }
}

impl std::error::Error for DomainError {}

/// Validate an identifier shared by domain entities.
fn validate_id(value: impl Into<String>) -> Result<String, DomainError> {
    let value = value.into();
    if value.is_empty()
        || value.len() > 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"-_".contains(&byte))
    {
        return Err(DomainError::InvalidId(value));
    }
    Ok(value)
}
