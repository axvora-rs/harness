//! Use cases: every mutation is authorized, tenant-checked, persisted, and
//! published in that order.

use axvora_authz::{Resource, Subject};
use axvora_tenancy::{TenantContext, ensure_tenant};

use super::{
    AccessControl, AppError, ContractRepository, CustomerRepository, DomainEvent, EventPublisher,
    Notifier,
};
use crate::domain::{Contract, ContractId, Customer, CustomerId};

/// Application service generic over its ports.
pub struct ContractService<C, K, E, A, N> {
    customers: C,
    contracts: K,
    events: E,
    access: A,
    notifier: N,
}

impl<C: CustomerRepository, K: ContractRepository, E: EventPublisher, A: AccessControl, N: Notifier>
    ContractService<C, K, E, A, N>
{
    pub fn new(customers: C, contracts: K, events: E, access: A, notifier: N) -> Self {
        Self {
            customers,
            contracts,
            events,
            access,
            notifier,
        }
    }

    pub fn create_customer(
        &mut self,
        context: &TenantContext,
        subject: &Subject,
        id: CustomerId,
        name: impl Into<String>,
    ) -> Result<Customer, AppError> {
        self.access.authorize(
            subject,
            "create",
            &Resource::new("customer").with_tenant(context.tenant().as_str()),
        )?;
        let customer = Customer::new(id, context.tenant().clone(), name)?;
        ensure_tenant(context, &customer)?;
        self.customers.insert(customer.clone())?;
        self.events.publish(&DomainEvent::CustomerCreated {
            tenant: context.tenant().as_str().to_owned(),
            customer: customer.id().as_str().to_owned(),
        })?;
        Ok(customer)
    }

    pub fn create_contract(
        &mut self,
        context: &TenantContext,
        subject: &Subject,
        id: ContractId,
        customer_id: &CustomerId,
        value_cents: u64,
    ) -> Result<Contract, AppError> {
        self.access.authorize(
            subject,
            "create",
            &Resource::new("contract").with_tenant(context.tenant().as_str()),
        )?;
        let customer = self
            .customers
            .get(context.tenant(), customer_id)?
            .ok_or_else(|| AppError::NotFound(customer_id.as_str().to_owned()))?;
        ensure_tenant(context, &customer)?;
        let contract = Contract::new(
            id,
            customer.id().clone(),
            context.tenant().clone(),
            value_cents,
        )?;
        self.contracts.insert(contract.clone())?;
        self.events.publish(&DomainEvent::ContractCreated {
            tenant: context.tenant().as_str().to_owned(),
            contract: contract.id().as_str().to_owned(),
            customer: customer.id().as_str().to_owned(),
            value_cents,
        })?;
        self.notifier.contract_created(context.tenant(), &contract);
        Ok(contract)
    }

    pub fn list_customers(
        &self,
        context: &TenantContext,
        subject: &Subject,
    ) -> Result<Vec<Customer>, AppError> {
        self.access.authorize(
            subject,
            "read",
            &Resource::new("customer").with_tenant(context.tenant().as_str()),
        )?;
        let customers = self.customers.list(context.tenant())?;
        for customer in &customers {
            ensure_tenant(context, customer)?;
        }
        Ok(customers)
    }

    pub fn activate_contract(
        &mut self,
        context: &TenantContext,
        subject: &Subject,
        id: &ContractId,
    ) -> Result<Contract, AppError> {
        self.access.authorize(
            subject,
            "update",
            &Resource::new("contract").with_tenant(context.tenant().as_str()),
        )?;
        let contract = self
            .contracts
            .get(context.tenant(), id)?
            .ok_or_else(|| AppError::NotFound(id.as_str().to_owned()))?;
        ensure_tenant(context, &contract)?;
        let contract = contract.activate()?;
        self.contracts.update(contract.clone())?;
        self.events.publish(&DomainEvent::ContractActivated {
            tenant: context.tenant().as_str().to_owned(),
            contract: contract.id().as_str().to_owned(),
        })?;
        Ok(contract)
    }

    pub fn list_contracts(
        &self,
        context: &TenantContext,
        subject: &Subject,
    ) -> Result<Vec<Contract>, AppError> {
        self.access.authorize(
            subject,
            "read",
            &Resource::new("contract").with_tenant(context.tenant().as_str()),
        )?;
        let contracts = self.contracts.list(context.tenant())?;
        for contract in &contracts {
            ensure_tenant(context, contract)?;
        }
        Ok(contracts)
    }

    pub fn events(&self) -> &E {
        &self.events
    }

    pub fn notifier(&self) -> &N {
        &self.notifier
    }
}
