//! Application errors. Infrastructure causes are preserved as text.

use crate::domain::DomainError;

/// A failed use case.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AppError {
    /// A domain invariant was violated.
    Domain(DomainError),
    /// Authorization denied the operation.
    Unauthorized(String),
    /// The record does not exist in the caller's tenant.
    NotFound(String),
    /// Tenant isolation rejected the record.
    CrossTenant(String),
    /// A repository or event adapter failed.
    Storage(String),
    /// Configuration is invalid.
    Configuration(String),
    /// Observability failed.
    Observability(String),
    /// The serving runtime failed.
    Runtime(String),
}

impl std::fmt::Display for AppError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Domain(error) => write!(formatter, "domain: {error}"),
            Self::Unauthorized(reason) => write!(formatter, "unauthorized: {reason}"),
            Self::NotFound(id) => write!(formatter, "not found: {id}"),
            Self::CrossTenant(reason) => write!(formatter, "cross-tenant: {reason}"),
            Self::Storage(reason) => write!(formatter, "storage: {reason}"),
            Self::Configuration(reason) => write!(formatter, "configuration: {reason}"),
            Self::Observability(reason) => write!(formatter, "observability: {reason}"),
            Self::Runtime(reason) => write!(formatter, "runtime: {reason}"),
        }
    }
}

impl std::error::Error for AppError {}

impl From<DomainError> for AppError {
    fn from(error: DomainError) -> Self {
        Self::Domain(error)
    }
}

impl From<axvora_tenancy::TenancyError> for AppError {
    fn from(error: axvora_tenancy::TenancyError) -> Self {
        match error {
            axvora_tenancy::TenancyError::CrossTenant { .. } => {
                Self::CrossTenant(error.to_string())
            }
            _ => Self::Configuration(error.to_string()),
        }
    }
}
