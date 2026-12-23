//! Application use cases and the ports they depend on.

mod error;
mod events;
mod ports;
mod service;

pub use error::AppError;
pub use events::DomainEvent;
pub use ports::{AccessControl, ContractRepository, CustomerRepository, EventPublisher, Notifier};
pub use service::ContractService;
