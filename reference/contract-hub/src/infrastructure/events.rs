//! In-process domain event and notification adapters.

use std::cell::RefCell;

use axvora_tenancy::TenantId;

use crate::application::{AppError, DomainEvent, EventPublisher, Notifier};
use crate::domain::Contract;

/// Records published events for tests and single-process hosts.
#[derive(Debug, Default)]
pub struct MemoryEvents {
    events: RefCell<Vec<DomainEvent>>,
}

impl MemoryEvents {
    pub fn recorded(&self) -> Vec<DomainEvent> {
        self.events.borrow().clone()
    }
}

impl EventPublisher for MemoryEvents {
    fn publish(&self, event: &DomainEvent) -> Result<(), AppError> {
        self.events.borrow_mut().push(event.clone());
        Ok(())
    }
}

/// Records notifications instead of sending them.
#[derive(Debug, Default)]
pub struct MemoryNotifier {
    sent: RefCell<Vec<String>>,
}

impl MemoryNotifier {
    pub fn recorded(&self) -> Vec<String> {
        self.sent.borrow().clone()
    }
}

impl Notifier for MemoryNotifier {
    fn contract_created(&self, tenant: &TenantId, contract: &Contract) {
        self.sent.borrow_mut().push(format!(
            "{}:{}:{}",
            tenant,
            contract.id(),
            contract.value_cents()
        ));
    }
}
