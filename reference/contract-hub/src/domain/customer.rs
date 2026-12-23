//! Customer aggregate. Every customer is tenant-owned.

use axvora_tenancy::{TenantId, TenantScoped};

use super::{DomainError, validate_id};

/// Stable customer identifier.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct CustomerId(String);

impl CustomerId {
    pub fn new(value: impl Into<String>) -> Result<Self, DomainError> {
        Ok(Self(validate_id(value)?))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for CustomerId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// A tenant-owned customer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Customer {
    id: CustomerId,
    tenant: TenantId,
    name: String,
}

impl Customer {
    pub fn new(
        id: CustomerId,
        tenant: TenantId,
        name: impl Into<String>,
    ) -> Result<Self, DomainError> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(DomainError::EmptyName);
        }
        Ok(Self { id, tenant, name })
    }

    pub fn id(&self) -> &CustomerId {
        &self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }
}

impl TenantScoped for Customer {
    fn tenant_id(&self) -> &TenantId {
        &self.tenant
    }
}
