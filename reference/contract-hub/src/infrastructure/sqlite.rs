//! SQLite persistence adapter with versioned migrations and a domain-event
//! outbox.
//!
//! The adapter implements the application ports directly, so the domain and
//! application layers never name SQLite. Every statement is parameterized and
//! tenant-scoped; the schema version is recorded in `schema_version` and
//! migrations run inside one transaction.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use axvora_tenancy::{TenantId, TenantScoped};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::json;

use crate::application::{
    AppError, ContractRepository, CustomerRepository, DomainEvent, EventPublisher,
};
use crate::domain::{Contract, ContractId, ContractStatus, Customer, CustomerId};

/// Current schema version. Bump with a new migration step.
pub const SCHEMA_VERSION: i64 = 1;

/// Shared, cloneable handle to one SQLite connection.
#[derive(Clone)]
pub struct SqliteStore {
    connection: Arc<Mutex<Connection>>,
}

impl std::fmt::Debug for SqliteStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("SqliteStore")
    }
}

impl SqliteStore {
    /// Open (or create) a database file and migrate it to the current schema.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, AppError> {
        let connection = Connection::open(path).map_err(storage)?;
        Self::from_connection(connection)
    }

    /// Open an in-memory database, for tests and ephemeral hosts.
    pub fn open_in_memory() -> Result<Self, AppError> {
        let connection = Connection::open_in_memory().map_err(storage)?;
        Self::from_connection(connection)
    }

    fn from_connection(connection: Connection) -> Result<Self, AppError> {
        connection
            .pragma_update(None, "foreign_keys", "ON")
            .map_err(storage)?;
        let store = Self {
            connection: Arc::new(Mutex::new(connection)),
        };
        store.migrate()?;
        Ok(store)
    }

    fn lock(&self) -> Result<MutexGuard<'_, Connection>, AppError> {
        self.connection.lock().map_err(|poisoned| {
            AppError::Storage(format!("database connection lock poisoned: {poisoned}"))
        })
    }

    /// Apply pending migrations in one transaction. Idempotent and refusing to
    /// run against a schema newer than this binary understands.
    pub fn migrate(&self) -> Result<(), AppError> {
        let mut connection = self.lock()?;
        let transaction = connection.transaction().map_err(storage)?;
        transaction
            .execute_batch("CREATE TABLE IF NOT EXISTS schema_version (version INTEGER NOT NULL);")
            .map_err(storage)?;
        let current: Option<i64> = transaction
            .query_row("SELECT version FROM schema_version LIMIT 1", [], |row| {
                row.get(0)
            })
            .optional()
            .map_err(storage)?;
        let current = current.unwrap_or(0);
        if current > SCHEMA_VERSION {
            return Err(AppError::Configuration(format!(
                "database schema {current} is newer than supported {SCHEMA_VERSION}"
            )));
        }
        if current < 1 {
            transaction
                .execute_batch(
                    "CREATE TABLE customers (
                         tenant TEXT NOT NULL,
                         id TEXT NOT NULL,
                         name TEXT NOT NULL,
                         PRIMARY KEY (tenant, id)
                     );
                     CREATE TABLE contracts (
                         tenant TEXT NOT NULL,
                         id TEXT NOT NULL,
                         customer TEXT NOT NULL,
                         value_cents INTEGER NOT NULL CHECK (value_cents > 0),
                         status TEXT NOT NULL,
                         PRIMARY KEY (tenant, id)
                     );
                     CREATE TABLE domain_events (
                         seq INTEGER PRIMARY KEY AUTOINCREMENT,
                         tenant TEXT NOT NULL,
                         kind TEXT NOT NULL,
                         payload TEXT NOT NULL
                     );
                     CREATE INDEX domain_events_tenant ON domain_events (tenant, seq);",
                )
                .map_err(storage)?;
        }
        transaction
            .execute("DELETE FROM schema_version", [])
            .map_err(storage)?;
        transaction
            .execute(
                "INSERT INTO schema_version (version) VALUES (?1)",
                [SCHEMA_VERSION],
            )
            .map_err(storage)?;
        transaction.commit().map_err(storage)
    }

    /// Round-trip check used by readiness probes.
    pub fn ping(&self) -> Result<(), AppError> {
        self.lock()?
            .query_row("SELECT 1", [], |_| Ok(()))
            .map_err(storage)
    }

    /// Events recorded by this store, oldest first. Used by tests and hosts
    /// that drain the outbox in-process.
    pub fn recorded_events(&self) -> Result<Vec<DomainEvent>, AppError> {
        let connection = self.lock()?;
        let mut statement = connection
            .prepare("SELECT kind, payload FROM domain_events ORDER BY seq")
            .map_err(storage)?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(storage)?;
        let mut events = Vec::new();
        for row in rows {
            let (kind, payload) = row.map_err(storage)?;
            events.push(decode_event(&kind, &payload)?);
        }
        Ok(events)
    }
}

impl CustomerRepository for SqliteStore {
    fn insert(&mut self, customer: Customer) -> Result<(), AppError> {
        self.lock()?
            .execute(
                "INSERT INTO customers (tenant, id, name) VALUES (?1, ?2, ?3)",
                params![
                    customer.tenant_id().as_str(),
                    customer.id().as_str(),
                    customer.name()
                ],
            )
            .map_err(storage)?;
        Ok(())
    }

    fn get(&self, tenant: &TenantId, id: &CustomerId) -> Result<Option<Customer>, AppError> {
        let row: Option<(String, String)> = self
            .lock()?
            .query_row(
                "SELECT id, name FROM customers WHERE tenant = ?1 AND id = ?2",
                params![tenant.as_str(), id.as_str()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(storage)?;
        row.map(|(id, name)| Ok(Customer::new(CustomerId::new(id)?, tenant.clone(), name)?))
            .transpose()
    }

    fn list(&self, tenant: &TenantId) -> Result<Vec<Customer>, AppError> {
        let connection = self.lock()?;
        let mut statement = connection
            .prepare("SELECT id, name FROM customers WHERE tenant = ?1 ORDER BY id")
            .map_err(storage)?;
        let rows = statement
            .query_map([tenant.as_str()], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(storage)?;
        let mut customers = Vec::new();
        for row in rows {
            let (id, name) = row.map_err(storage)?;
            customers.push(Customer::new(CustomerId::new(id)?, tenant.clone(), name)?);
        }
        Ok(customers)
    }
}

impl ContractRepository for SqliteStore {
    fn insert(&mut self, contract: Contract) -> Result<(), AppError> {
        self.lock()?
            .execute(
                "INSERT INTO contracts (tenant, id, customer, value_cents, status)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    contract.tenant_id().as_str(),
                    contract.id().as_str(),
                    contract.customer().as_str(),
                    to_sql_amount(contract.value_cents())?,
                    contract.status().as_str()
                ],
            )
            .map_err(storage)?;
        Ok(())
    }

    fn update(&mut self, contract: Contract) -> Result<(), AppError> {
        let changed = self
            .lock()?
            .execute(
                "UPDATE contracts SET customer = ?3, value_cents = ?4, status = ?5
                 WHERE tenant = ?1 AND id = ?2",
                params![
                    contract.tenant_id().as_str(),
                    contract.id().as_str(),
                    contract.customer().as_str(),
                    to_sql_amount(contract.value_cents())?,
                    contract.status().as_str()
                ],
            )
            .map_err(storage)?;
        if changed != 1 {
            return Err(AppError::Storage(format!(
                "contract {} was not found during update",
                contract.id().as_str()
            )));
        }
        Ok(())
    }

    fn get(&self, tenant: &TenantId, id: &ContractId) -> Result<Option<Contract>, AppError> {
        let row: Option<(String, String, i64, String)> = self
            .lock()?
            .query_row(
                "SELECT id, customer, value_cents, status
                 FROM contracts WHERE tenant = ?1 AND id = ?2",
                params![tenant.as_str(), id.as_str()],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()
            .map_err(storage)?;
        row.map(|(id, customer, value_cents, status)| {
            restore_contract(
                tenant.clone(),
                id,
                customer,
                from_sql_amount(value_cents)?,
                &status,
            )
        })
        .transpose()
    }

    fn list(&self, tenant: &TenantId) -> Result<Vec<Contract>, AppError> {
        let connection = self.lock()?;
        let mut statement = connection
            .prepare(
                "SELECT id, customer, value_cents, status
                 FROM contracts WHERE tenant = ?1 ORDER BY id",
            )
            .map_err(storage)?;
        let rows = statement
            .query_map([tenant.as_str()], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })
            .map_err(storage)?;
        let mut contracts = Vec::new();
        for row in rows {
            let (id, customer, value_cents, status) = row.map_err(storage)?;
            contracts.push(restore_contract(
                tenant.clone(),
                id,
                customer,
                from_sql_amount(value_cents)?,
                &status,
            )?);
        }
        Ok(contracts)
    }
}

impl EventPublisher for SqliteStore {
    fn publish(&self, event: &DomainEvent) -> Result<(), AppError> {
        let (tenant, payload) = encode_event(event);
        self.lock()?
            .execute(
                "INSERT INTO domain_events (tenant, kind, payload) VALUES (?1, ?2, ?3)",
                params![tenant, event.kind(), payload.to_string()],
            )
            .map_err(storage)?;
        Ok(())
    }
}

fn restore_contract(
    tenant: TenantId,
    id: String,
    customer: String,
    value_cents: u64,
    status: &str,
) -> Result<Contract, AppError> {
    let status = ContractStatus::parse(status).ok_or_else(|| {
        AppError::Storage(format!("unknown persisted contract status `{status}`"))
    })?;
    Ok(Contract::restore(
        ContractId::new(id)?,
        CustomerId::new(customer)?,
        tenant,
        value_cents,
        status,
    )?)
}

fn encode_event(event: &DomainEvent) -> (String, serde_json::Value) {
    match event {
        DomainEvent::CustomerCreated { tenant, customer } => (
            tenant.clone(),
            json!({ "tenant": tenant, "customer": customer }),
        ),
        DomainEvent::ContractCreated {
            tenant,
            contract,
            customer,
            value_cents,
        } => (
            tenant.clone(),
            json!({
                "tenant": tenant,
                "contract": contract,
                "customer": customer,
                "value_cents": value_cents,
            }),
        ),
        DomainEvent::ContractActivated { tenant, contract } => (
            tenant.clone(),
            json!({ "tenant": tenant, "contract": contract }),
        ),
    }
}

fn decode_event(kind: &str, payload: &str) -> Result<DomainEvent, AppError> {
    let value: serde_json::Value = serde_json::from_str(payload)
        .map_err(|error| AppError::Storage(format!("invalid event payload: {error}")))?;
    let text = |name: &str| -> Result<String, AppError> {
        value
            .get(name)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| AppError::Storage(format!("event `{kind}` is missing `{name}`")))
    };
    match kind {
        "customer.created" => Ok(DomainEvent::CustomerCreated {
            tenant: text("tenant")?,
            customer: text("customer")?,
        }),
        "contract.created" => Ok(DomainEvent::ContractCreated {
            tenant: text("tenant")?,
            contract: text("contract")?,
            customer: text("customer")?,
            value_cents: value
                .get("value_cents")
                .and_then(serde_json::Value::as_u64)
                .ok_or_else(|| {
                    AppError::Storage("contract event is missing `value_cents`".into())
                })?,
        }),
        "contract.activated" => Ok(DomainEvent::ContractActivated {
            tenant: text("tenant")?,
            contract: text("contract")?,
        }),
        other => Err(AppError::Storage(format!("unknown event kind `{other}`"))),
    }
}

fn storage(error: rusqlite::Error) -> AppError {
    AppError::Storage(error.to_string())
}

/// SQLite integers are signed; contract amounts are unsigned. Both
/// conversions are checked so a stored value can never silently wrap.
fn to_sql_amount(value: u64) -> Result<i64, AppError> {
    i64::try_from(value).map_err(|error| {
        AppError::Storage(format!("contract amount exceeds storage range: {error}"))
    })
}

fn from_sql_amount(value: i64) -> Result<u64, AppError> {
    u64::try_from(value).map_err(|error| {
        AppError::Storage(format!(
            "negative stored contract amount `{value}`: {error}"
        ))
    })
}
