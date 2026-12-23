//! Infrastructure adapters: in-memory persistence, events, authorization,
//! notifications, and health. Each implements an application port.

pub mod authz;
pub mod events;
pub mod health;
pub mod memory;
pub mod sqlite;

pub use authz::RbacAccess;
pub use events::{MemoryEvents, MemoryNotifier};
pub use health::Health;
pub use memory::{MemoryContracts, MemoryCustomers};
pub use sqlite::SqliteStore;

use crate::application::{AppError, ContractService};

/// Fully wired in-memory reference application service.
pub type Hub =
    ContractService<MemoryCustomers, MemoryContracts, MemoryEvents, RbacAccess, MemoryNotifier>;

/// Reference service backed by the persistent SQLite adapter.
pub type SqliteHub =
    ContractService<SqliteStore, SqliteStore, SqliteStore, RbacAccess, MemoryNotifier>;

/// Compose the in-memory reference application from its adapters.
pub fn build_hub() -> Result<(Hub, Health), AppError> {
    let access =
        RbacAccess::member().map_err(|error| AppError::Configuration(error.to_string()))?;
    let service = ContractService::new(
        MemoryCustomers::default(),
        MemoryContracts::default(),
        MemoryEvents::default(),
        access,
        MemoryNotifier::default(),
    );
    let health = Health::new()?;
    Ok((service, health))
}

/// Compose the persistent reference application over one SQLite store.
///
/// The same store instance backs the customer repository, the contract
/// repository, and the domain-event outbox so they share one transaction
/// boundary.
pub fn build_sqlite_hub(store: SqliteStore) -> Result<SqliteHub, AppError> {
    let access =
        RbacAccess::member().map_err(|error| AppError::Configuration(error.to_string()))?;
    Ok(ContractService::new(
        store.clone(),
        store.clone(),
        store,
        access,
        MemoryNotifier::default(),
    ))
}
