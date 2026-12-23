//! Health, readiness, and metrics adapter over AXVORA observability.

use axvora_core::ServiceId;
use axvora_observability::{
    HealthRegistry, HealthReport, HealthScope, HealthStatus, Metrics, ObservabilityError,
};

use crate::application::AppError;

/// Readiness and metrics for the reference application.
pub struct Health {
    service: ServiceId,
    registry: HealthRegistry,
    metrics: Metrics,
}

impl Health {
    pub fn new() -> Result<Self, AppError> {
        let service = ServiceId::new("contract.hub")
            .map_err(|error| AppError::Configuration(error.to_string()))?;
        Ok(Self {
            service,
            registry: HealthRegistry::new(),
            metrics: Metrics::new(64),
        })
    }

    /// Record readiness for the service and its stores.
    pub fn mark_ready(&self) -> Result<(), AppError> {
        self.registry
            .report(
                "contract-hub",
                HealthStatus::Healthy,
                Some(self.service.to_string()),
                HealthScope::READINESS,
            )
            .map_err(observability)?;
        self.metrics
            .increment("contract_hub_ready_total", &[])
            .map_err(observability)?;
        Ok(())
    }

    pub fn readiness(&self) -> Result<HealthReport, AppError> {
        self.registry.readiness().map_err(observability)
    }

    pub fn metrics(&self) -> Result<String, AppError> {
        self.metrics.render_prometheus().map_err(observability)
    }

    /// Count one served HTTP request. Metric failures are returned so the
    /// caller can log them; they never fail the request itself.
    pub fn record_http(&self, method: &str, status: u16) -> Result<(), AppError> {
        let status = status.to_string();
        self.metrics
            .increment(
                "contract_hub_http_requests_total",
                &[("method", method), ("status", &status)],
            )
            .map(|_| ())
            .map_err(observability)
    }
}

fn observability(error: ObservabilityError) -> AppError {
    AppError::Observability(error.to_string())
}
