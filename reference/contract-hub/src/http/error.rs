//! Mapping application failures onto RFC 9457 problem responses.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axvora_api::Problem;

use crate::application::AppError;

/// The error type of every handler.
///
/// The RFC 9457 document is boxed so `Result`s stay small; it still renders
/// exactly like [`Problem`].
#[derive(Debug)]
pub struct ApiError(Box<Problem>);

impl ApiError {
    pub fn new(problem: Problem) -> Self {
        Self(Box::new(problem))
    }
}

impl From<Problem> for ApiError {
    fn from(problem: Problem) -> Self {
        Self::new(problem)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (*self.0).into_response()
    }
}

/// Translate an error into a problem document.
///
/// Internal storage causes are logged but not returned: clients get a stable
/// message while the operator keeps the details.
pub fn problem(error: impl Into<AppError>) -> Problem {
    let error = error.into();
    let status = match &error {
        AppError::Domain(_) => StatusCode::BAD_REQUEST,
        AppError::Unauthorized(_) => StatusCode::FORBIDDEN,
        AppError::NotFound(_) | AppError::CrossTenant(_) => StatusCode::NOT_FOUND,
        AppError::Storage(_) | AppError::Runtime(_) => StatusCode::INTERNAL_SERVER_ERROR,
        AppError::Configuration(_) | AppError::Observability(_) => StatusCode::SERVICE_UNAVAILABLE,
    };
    if matches!(error, AppError::Storage(_) | AppError::Runtime(_)) {
        tracing::error!(error = %error, "request failed");
        return Problem::from_status(status).with_detail("internal server error");
    }
    Problem::from_status(status).with_detail(error.to_string())
}

/// A poisoned shared-state lock: a bug, never a client error.
pub fn unavailable() -> Problem {
    Problem::from_status(StatusCode::INTERNAL_SERVER_ERROR).with_detail("service state unavailable")
}
