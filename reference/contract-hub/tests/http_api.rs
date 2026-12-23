//! HTTP interface tests: authentication, tenant isolation, persistence,
//! migrations, health, and metrics.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use axvora_authz::Subject;
use contract_hub::http::{AppState, TokenAuth, build_router};
use contract_hub::infrastructure::{Health, SqliteStore};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

fn app(store: SqliteStore) -> Router {
    let auth = TokenAuth::new([
        (
            "acme-token".to_owned(),
            Subject::new("alice")
                .with_tenant("acme")
                .with_role("member"),
        ),
        (
            "globex-token".to_owned(),
            Subject::new("bob")
                .with_tenant("globex")
                .with_role("member"),
        ),
        ("tenantless-token".to_owned(), Subject::new("carol")),
    ]);
    let health = Health::new().expect("health");
    health.mark_ready().expect("ready");
    let state = AppState::new(store, health, auth).expect("state composes");
    build_router(state)
}

fn get(path: &str, token: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder().method("GET").uri(path);
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    builder.body(Body::empty()).expect("request")
}

fn post(path: &str, token: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::from(body.to_string()))
        .expect("request")
}

async fn call(app: &Router, request: Request<Body>) -> (StatusCode, Value, String) {
    let response = app.clone().oneshot(request).await.expect("request served");
    let status = response.status();
    let body = response
        .into_body()
        .collect()
        .await
        .expect("body collected")
        .to_bytes();
    let text = String::from_utf8_lossy(&body).into_owned();
    let json = serde_json::from_str(&text).unwrap_or(Value::Null);
    (status, json, text)
}

#[tokio::test]
async fn unauthenticated_and_tenantless_requests_are_refused() {
    let app = app(SqliteStore::open_in_memory().expect("store"));
    let (status, _, _) = call(&app, get("/v1/customers", None)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, _, _) = call(&app, get("/v1/customers", Some("unknown"))).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, problem, _) = call(&app, get("/v1/customers", Some("tenantless-token"))).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(problem["status"], 403);
}

#[tokio::test]
async fn customers_are_isolated_by_the_authenticated_tenant() {
    let app = app(SqliteStore::open_in_memory().expect("store"));
    // A tenant in the body is not a field of the request type and must be
    // ignored: identity only comes from the bearer token.
    let body = json!({ "id": "cust-1", "name": "Acme Corp", "tenant": "globex" });
    let (status, customer, _) = call(&app, post("/v1/customers", "acme-token", body)).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(customer["tenant"], "acme");

    let (_, acme, _) = call(&app, get("/v1/customers", Some("acme-token"))).await;
    assert_eq!(acme.as_array().expect("list").len(), 1);
    let (_, globex, _) = call(&app, get("/v1/customers", Some("globex-token"))).await;
    assert_eq!(globex.as_array().expect("list").len(), 0);

    // A contract may only reference a customer in the caller's tenant. The
    // foreign tenant is reported as not found, never as another tenant's data.
    let body = json!({ "id": "contract-1", "customer_id": "cust-1", "value_cents": 100 });
    let (status, _, _) = call(&app, post("/v1/contracts", "globex-token", body)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let body = json!({ "id": "contract-1", "customer_id": "cust-1", "value_cents": 100 });
    let (status, contract, _) = call(&app, post("/v1/contracts", "acme-token", body)).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(contract["tenant"], "acme");
    assert_eq!(contract["status"], "draft");

    let contract_id = contract["id"].as_str().expect("contract id");
    let activate = format!("/v1/contracts/{contract_id}/activate");
    let (status, activated, _) = call(&app, post(&activate, "acme-token", json!({}))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(activated["status"], "active");

    // Activation is tenant-scoped: a foreign tenant sees "not found".
    let (status, _, _) = call(&app, post(&activate, "globex-token", json!({}))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn invalid_domain_input_is_a_client_error() {
    let app = app(SqliteStore::open_in_memory().expect("store"));
    let body = json!({ "id": "cust-1", "name": "  " });
    let (status, problem, _) = call(&app, post("/v1/customers", "acme-token", body)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(problem["status"], 400);
}

#[tokio::test]
async fn data_survives_reopen_and_migrations_are_idempotent() {
    let directory = tempfile::tempdir().expect("tempdir");
    let path = directory.path().join("contract-hub.db");

    {
        let store = SqliteStore::open(&path).expect("store");
        let app = app(store.clone());
        let body = json!({ "id": "cust-1", "name": "Acme Corp" });
        let (status, _, _) = call(&app, post("/v1/customers", "acme-token", body)).await;
        assert_eq!(status, StatusCode::CREATED);
        // The domain event was persisted in the outbox, not just in memory.
        assert_eq!(store.recorded_events().expect("events").len(), 1);
    }

    let reopened = SqliteStore::open(&path).expect("reopen");
    reopened.migrate().expect("migration is idempotent");
    let app = app(reopened);
    let (status, customers, _) = call(&app, get("/v1/customers", Some("acme-token"))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(customers.as_array().expect("list").len(), 1);
}

#[tokio::test]
async fn health_readiness_and_metrics_are_exposed() {
    let app = app(SqliteStore::open_in_memory().expect("store"));
    let (status, _, _) = call(&app, get("/health/live", None)).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, ready, _) = call(&app, get("/health/ready", None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ready["status"], "ready");

    let body = json!({ "id": "cust-1", "name": "Acme Corp" });
    let _ = call(&app, post("/v1/customers", "acme-token", body)).await;
    let (status, _, metrics) = call(&app, get("/metrics", None)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(metrics.contains("contract_hub_http_requests_total"));
    assert!(metrics.contains("contract_hub_ready_total"));
}
