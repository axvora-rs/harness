//! Router, shared state, handlers, and request instrumentation.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use axum::extract::{Path, Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use axvora_api::Problem;
use axvora_authz::Subject;
use axvora_tenancy::{TenantContext, TenantId, TenantScoped};
use serde::{Deserialize, Serialize};

use super::auth::{Principal, TokenAuth};
use super::error::{ApiError, problem, unavailable};
use crate::application::AppError;
use crate::domain::{Contract, ContractId, Customer, CustomerId};
use crate::infrastructure::{Health, SqliteHub, SqliteStore, build_sqlite_hub};

/// Shared, cheaply cloneable state for every request.
#[derive(Clone)]
pub struct AppState {
    service: Arc<Mutex<SqliteHub>>,
    store: SqliteStore,
    health: Arc<Health>,
    auth: TokenAuth,
}

impl AppState {
    /// Compose the HTTP adapter over a migrated store.
    pub fn new(store: SqliteStore, health: Health, auth: TokenAuth) -> Result<Self, AppError> {
        Ok(Self {
            service: Arc::new(Mutex::new(build_sqlite_hub(store.clone())?)),
            store,
            health: Arc::new(health),
            auth,
        })
    }

    pub fn auth(&self) -> &TokenAuth {
        &self.auth
    }

    pub fn health(&self) -> &Health {
        &self.health
    }

    pub fn store(&self) -> &SqliteStore {
        &self.store
    }
}

/// Build the complete API router.
pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/health/live", get(liveness))
        .route("/health/ready", get(readiness))
        .route("/metrics", get(metrics))
        .route("/v1/customers", get(list_customers).post(create_customer))
        .route("/v1/contracts", get(list_contracts).post(create_contract))
        .route(
            "/v1/contracts/{id}/activate",
            axum::routing::post(activate_contract),
        )
        .layer(middleware::from_fn_with_state(
            state.clone(),
            record_request,
        ))
        .with_state(state)
}

// ---------------------------------------------------------------------------
// Views and request bodies
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct CustomerView {
    id: String,
    name: String,
    tenant: String,
}

impl From<&Customer> for CustomerView {
    fn from(customer: &Customer) -> Self {
        Self {
            id: customer.id().as_str().to_owned(),
            name: customer.name().to_owned(),
            tenant: customer.tenant_id().to_string(),
        }
    }
}

#[derive(Serialize)]
struct ContractView {
    id: String,
    customer: String,
    value_cents: u64,
    status: &'static str,
    tenant: String,
}

impl From<&Contract> for ContractView {
    fn from(contract: &Contract) -> Self {
        Self {
            id: contract.id().as_str().to_owned(),
            customer: contract.customer().as_str().to_owned(),
            value_cents: contract.value_cents(),
            status: contract.status().as_str(),
            tenant: contract.tenant_id().to_string(),
        }
    }
}

#[derive(Deserialize)]
struct CreateCustomer {
    id: String,
    name: String,
}

#[derive(Deserialize)]
struct CreateContract {
    id: String,
    customer_id: String,
    value_cents: u64,
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

async fn liveness() -> StatusCode {
    StatusCode::NO_CONTENT
}

async fn readiness(State(state): State<AppState>) -> Response {
    match (state.store().ping(), state.health().readiness()) {
        (Ok(()), Ok(report)) => {
            let status = StatusCode::from_u16(report.http_status())
                .unwrap_or(StatusCode::SERVICE_UNAVAILABLE);
            let body = serde_json::json!({
                "status": if report.is_ready() { "ready" } else { "unhealthy" },
                "components": report.components.len(),
            });
            (status, Json(body)).into_response()
        }
        (Err(error), _) | (_, Err(error)) => problem(error).into_response(),
    }
}

async fn metrics(State(state): State<AppState>) -> Response {
    match state.health().metrics() {
        Ok(text) => ([(header::CONTENT_TYPE, "text/plain; version=0.0.4")], text).into_response(),
        Err(error) => problem(error).into_response(),
    }
}

async fn create_customer(
    State(state): State<AppState>,
    principal: Principal,
    Json(body): Json<CreateCustomer>,
) -> Result<Response, ApiError> {
    let context = tenant_context(&principal.0)?;
    let id = CustomerId::new(body.id).map_err(problem)?;
    let customer = {
        let mut service = service(&state)?;
        service
            .create_customer(&context, &principal.0, id, body.name)
            .map_err(problem)?
    };
    Ok((StatusCode::CREATED, Json(CustomerView::from(&customer))).into_response())
}

async fn list_customers(
    State(state): State<AppState>,
    principal: Principal,
) -> Result<Json<Vec<CustomerView>>, ApiError> {
    let context = tenant_context(&principal.0)?;
    let customers = service(&state)?
        .list_customers(&context, &principal.0)
        .map_err(problem)?;
    Ok(Json(customers.iter().map(CustomerView::from).collect()))
}

async fn create_contract(
    State(state): State<AppState>,
    principal: Principal,
    Json(body): Json<CreateContract>,
) -> Result<Response, ApiError> {
    let context = tenant_context(&principal.0)?;
    let id = ContractId::new(body.id).map_err(problem)?;
    let customer = CustomerId::new(body.customer_id).map_err(problem)?;
    let contract = {
        let mut service = service(&state)?;
        service
            .create_contract(&context, &principal.0, id, &customer, body.value_cents)
            .map_err(problem)?
    };
    Ok((StatusCode::CREATED, Json(ContractView::from(&contract))).into_response())
}

async fn activate_contract(
    State(state): State<AppState>,
    principal: Principal,
    Path(id): Path<String>,
) -> Result<Json<ContractView>, ApiError> {
    let context = tenant_context(&principal.0)?;
    let id = ContractId::new(id).map_err(problem)?;
    let contract = {
        let mut service = service(&state)?;
        service
            .activate_contract(&context, &principal.0, &id)
            .map_err(problem)?
    };
    Ok(Json(ContractView::from(&contract)))
}

async fn list_contracts(
    State(state): State<AppState>,
    principal: Principal,
) -> Result<Json<Vec<ContractView>>, ApiError> {
    let context = tenant_context(&principal.0)?;
    let contracts = service(&state)?
        .list_contracts(&context, &principal.0)
        .map_err(problem)?;
    Ok(Json(contracts.iter().map(ContractView::from).collect()))
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn service(state: &AppState) -> Result<MutexGuard<'_, SqliteHub>, ApiError> {
    state
        .service
        .lock()
        .map_err(|_| ApiError::from(unavailable()))
}

/// The tenant of a request is the authenticated subject's tenant, never a
/// request field. A subject without a tenant is refused.
fn tenant_context(subject: &Subject) -> Result<TenantContext, ApiError> {
    let tenant = subject.tenant.as_deref().ok_or_else(|| {
        Problem::from_status(StatusCode::FORBIDDEN).with_detail("subject is not bound to a tenant")
    })?;
    let tenant = TenantId::new(tenant).map_err(|error| {
        Problem::from_status(StatusCode::FORBIDDEN).with_detail(error.to_string())
    })?;
    Ok(TenantContext::new(tenant))
}

/// Bounded, structured request record plus a Prometheus counter.
async fn record_request(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let started = Instant::now();
    let response = next.run(request).await;
    let status = response.status().as_u16();
    if let Err(error) = state.health().record_http(method.as_str(), status) {
        tracing::warn!(%error, "failed to record request metric");
    }
    tracing::info!(
        method = %method,
        path,
        status,
        elapsed_ms = started.elapsed().as_millis() as u64,
        "http request"
    );
    response
}
