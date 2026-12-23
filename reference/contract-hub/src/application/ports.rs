//! Ports implemented by infrastructure adapters.

use axvora_authz::{Resource, Subject};
use axvora_tenancy::TenantId;

use super::{AppError, DomainEvent};
use crate::domain::{Contract, ContractId, Customer, CustomerId};

/// Tenant-scoped customer persistence.
pub trait CustomerRepository {
    fn insert(&mut self, customer: Customer) -> Result<(), AppError>;
    fn get(&self, tenant: &TenantId, id: &CustomerId) -> Result<Option<Customer>, AppError>;
    fn list(&self, tenant: &TenantId) -> Result<Vec<Customer>, AppError>;
}

/// Tenant-scoped contract persistence.
pub trait ContractRepository {
    fn insert(&mut self, contract: Contract) -> Result<(), AppError>;
    /// Persist a state change of an existing tenant-owned contract.
    fn update(&mut self, contract: Contract) -> Result<(), AppError>;
    fn get(&self, tenant: &TenantId, id: &ContractId) -> Result<Option<Contract>, AppError>;
    fn list(&self, tenant: &TenantId) -> Result<Vec<Contract>, AppError>;
}

/// Publishes domain events.
pub trait EventPublisher {
    fn publish(&self, event: &DomainEvent) -> Result<(), AppError>;
}

/// Authorization boundary. Implementations must fail closed.
pub trait AccessControl {
    fn authorize(
        &self,
        subject: &Subject,
        action: &str,
        resource: &Resource,
    ) -> Result<(), AppError>;
}

/// Optional outbound notification.
pub trait Notifier {
    fn contract_created(&self, tenant: &TenantId, contract: &Contract);
}
