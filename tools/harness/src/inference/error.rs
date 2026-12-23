//! Safe error classes for local inference providers.

use std::fmt;

/// Safe error classes for local inference providers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InferenceError {
    CloudModelNotAllowed,
    InvalidClientConfig,
    InvalidRequest,
    RequestTooLarge,
    Transport,
    HttpStatus(u16),
    InvalidResponse,
    UnsupportedCapability(&'static str),
}

/// Backward-compatible name for provider-neutral inference errors.
pub type OllamaError = InferenceError;

impl InferenceError {
    /// Stable machine-readable error code.
    pub const fn code(self) -> &'static str {
        match self {
            Self::CloudModelNotAllowed => "inference.cloud_model_not_allowed",
            Self::InvalidClientConfig => "inference.invalid_client_config",
            Self::InvalidRequest => "inference.invalid_request",
            Self::RequestTooLarge => "inference.request_too_large",
            Self::Transport => "inference.transport",
            Self::HttpStatus(_) => "inference.http_status",
            Self::InvalidResponse => "inference.invalid_response",
            Self::UnsupportedCapability(_) => "inference.unsupported_capability",
        }
    }
}

impl fmt::Display for InferenceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::CloudModelNotAllowed => "Cloud models are not allowed by local-only policy",
            Self::InvalidClientConfig => "invalid inference client configuration",
            Self::InvalidRequest => "invalid inference request",
            Self::RequestTooLarge => "inference request exceeds the local size limit",
            Self::Transport => "inference transport failed",
            Self::HttpStatus(_) => "inference provider returned an HTTP error",
            Self::InvalidResponse => "invalid inference response",
            Self::UnsupportedCapability(capability) => {
                return write!(formatter, "provider does not support {capability}");
            }
        };
        formatter.write_str(message)
    }
}

impl std::error::Error for InferenceError {}
