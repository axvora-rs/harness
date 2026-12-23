//! In-memory, tenant-scoped repositories.

use std::collections::BTreeMap;

use axvora_tenancy::{TenantId, TenantScoped};

use crate::application::{AppError, ContractRepository, CustomerRepository};
use crate::domain::{Contract, ContractId, Customer, CustomerId};

/// In-memory customer store keyed by `(tenant, id)`.
#[derive(Debug, Default)]
pub struct MemoryCustomers {
    rows: BTreeMap<(TenantId, CustomerId), Customer>,
}

impl CustomerRepository for MemoryCustomers {
    fn insert(&mut self, customer: Customer) -> Result<(), AppError> {
        let key = (customer.tenant_id().clone(), customer.id().clone());
        self.rows.insert(key, customer);
        Ok(())
    }

    fn get(&self, tenant: &TenantId, id: &CustomerId) -> Result<Option<Customer>, AppError> {
        Ok(self.rows.get(&(tenant.clone(), id.clone())).cloned())
    }

    fn list(&self, tenant: &TenantId) -> Result<Vec<Customer>, AppError> {
        Ok(self
            .rows
            .iter()
            .filter(|((owner, _), _)| owner == tenant)
            .map(|(_, customer)| customer.clone())
            .collect())
    }
}

/// In-memory contract store keyed by `(tenant, id)`.
#[derive(Debug, Default)]
pub struct MemoryContracts {
    rows: BTreeMap<(TenantId, ContractId), Contract>,
}

impl ContractRepository for MemoryContracts {
    fn insert(&mut self, contract: Contract) -> Result<(), AppError> {
        let key = (contract.tenant_id().clone(), contract.id().clone());
        self.rows.insert(key, contract);
        Ok(())
    }

    fn update(&mut self, contract: Contract) -> Result<(), AppError> {
        let key = (contract.tenant_id().clone(), contract.id().clone());
        if !self.rows.contains_key(&key) {
            return Err(AppError::NotFound(contract.id().as_str().to_owned()));
        }
        self.rows.insert(key, contract);
        Ok(())
    }

    fn get(&self, tenant: &TenantId, id: &ContractId) -> Result<Option<Contract>, AppError> {
        Ok(self.rows.get(&(tenant.clone(), id.clone())).cloned())
    }

    fn list(&self, tenant: &TenantId) -> Result<Vec<Contract>, AppError> {
        Ok(self
            .rows
            .iter()
            .filter(|((owner, _), _)| owner == tenant)
            .map(|(_, contract)| contract.clone())
            .collect())
    }
}
