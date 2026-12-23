//! Contract aggregate. Contracts belong to one customer and one tenant.

use axvora_tenancy::{TenantId, TenantScoped};

use super::{CustomerId, DomainError, validate_id};

/// Stable contract identifier.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ContractId(String);

impl ContractId {
    pub fn new(value: impl Into<String>) -> Result<Self, DomainError> {
        Ok(Self(validate_id(value)?))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for ContractId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Lifecycle of a contract.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContractStatus {
    Draft,
    Active,
    Terminated,
}

impl ContractStatus {
    /// Stable wire/storage name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Active => "active",
            Self::Terminated => "terminated",
        }
    }

    /// Parse a persisted status; unknown values are rejected, never defaulted.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "draft" => Some(Self::Draft),
            "active" => Some(Self::Active),
            "terminated" => Some(Self::Terminated),
            _ => None,
        }
    }
}

/// A tenant-owned contract for one customer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Contract {
    id: ContractId,
    customer: CustomerId,
    tenant: TenantId,
    value_cents: u64,
    status: ContractStatus,
}

impl Contract {
    pub fn new(
        id: ContractId,
        customer: CustomerId,
        tenant: TenantId,
        value_cents: u64,
    ) -> Result<Self, DomainError> {
        if value_cents == 0 {
            return Err(DomainError::InvalidAmount);
        }
        Ok(Self {
            id,
            customer,
            tenant,
            value_cents,
            status: ContractStatus::Draft,
        })
    }

    /// Rehydrate a persisted contract without replaying lifecycle transitions.
    ///
    /// Invariants are re-checked so corrupted storage cannot introduce an
    /// invalid aggregate.
    pub fn restore(
        id: ContractId,
        customer: CustomerId,
        tenant: TenantId,
        value_cents: u64,
        status: ContractStatus,
    ) -> Result<Self, DomainError> {
        if value_cents == 0 {
            return Err(DomainError::InvalidAmount);
        }
        Ok(Self {
            id,
            customer,
            tenant,
            value_cents,
            status,
        })
    }

    /// Activate a draft contract. Terminated contracts cannot reactivate.
    pub fn activate(mut self) -> Result<Self, DomainError> {
        if self.status == ContractStatus::Terminated {
            return Err(DomainError::InvalidId(format!(
                "contract {} is terminated",
                self.id.0
            )));
        }
        self.status = ContractStatus::Active;
        Ok(self)
    }

    pub fn id(&self) -> &ContractId {
        &self.id
    }

    pub fn customer(&self) -> &CustomerId {
        &self.customer
    }

    pub fn value_cents(&self) -> u64 {
        self.value_cents
    }

    pub fn status(&self) -> ContractStatus {
        self.status
    }
}

impl TenantScoped for Contract {
    fn tenant_id(&self) -> &TenantId {
        &self.tenant
    }
}
