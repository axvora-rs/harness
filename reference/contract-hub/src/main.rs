//! Contract Hub HTTP server: configuration, structured logging, migrations,
//! and graceful shutdown.

use std::net::SocketAddr;
use std::process::ExitCode;

use axvora_observability::logging::{LogConfig, LogLevel, init_logging};
use contract_hub::application::AppError;
use contract_hub::http::{AppState, TokenAuth, build_router};
use contract_hub::infrastructure::{Health, SqliteStore};

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("contract-hub: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), AppError> {
    let level = match std::env::var("CONTRACT_HUB_LOG") {
        Ok(value) => value
            .parse::<LogLevel>()
            .map_err(|error| AppError::Configuration(error.to_string()))?,
        Err(_) => LogLevel::Info,
    };
    init_logging(&LogConfig::new(level))
        .map_err(|error| AppError::Configuration(error.to_string()))?;

    let address: SocketAddr = env_or("CONTRACT_HUB_ADDR", "127.0.0.1:8080")
        .parse()
        .map_err(|error| AppError::Configuration(format!("invalid CONTRACT_HUB_ADDR: {error}")))?;
    let database = env_or("CONTRACT_HUB_DATABASE", "contract-hub.db");
    let tokens = std::env::var("CONTRACT_HUB_TOKENS").map_err(|_| {
        AppError::Configuration(
            "CONTRACT_HUB_TOKENS must be set as `token:tenant:role[, ...]`".to_owned(),
        )
    })?;

    let store = SqliteStore::open(&database)?;
    let health = Health::new()?;
    health.mark_ready()?;
    let auth = TokenAuth::from_spec(&tokens).map_err(AppError::Configuration)?;
    let state = AppState::new(store, health, auth)?;

    let listener = tokio::net::TcpListener::bind(address)
        .await
        .map_err(|error| AppError::Runtime(format!("cannot bind {address}: {error}")))?;
    tracing::info!(%address, database, "contract-hub listening");
    axum::serve(listener, build_router(state))
        .with_graceful_shutdown(shutdown_signal())
        .await
        .map_err(|error| AppError::Runtime(format!("http server failed: {error}")))
}

fn env_or(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.to_owned())
}

/// Resolve on SIGINT or SIGTERM so an orchestrator can drain connections.
async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(error) = tokio::signal::ctrl_c().await {
            tracing::error!(%error, "failed to listen for ctrl-c");
        }
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(error) => tracing::error!(%error, "failed to listen for SIGTERM"),
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("shutdown signal received; draining connections");
}
