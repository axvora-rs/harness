//! Safe error classes for request construction and model output validation.

use std::fmt;

/// Safe error classes for request construction and model output validation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecisionError {
    CloudModelNotAllowed,
    InvalidRequest,
    InvalidQuestionName,
    InvalidQuestion,
    RequestTooLarge,
    InvalidClientConfig,
    Transport,
    HttpStatus(u16),
    InvalidResponse,
    InvalidPolicy,
    UnsupportedCapability(&'static str),
}

impl DecisionError {
    /// Stable machine-readable error code.
    pub const fn code(self) -> &'static str {
        match self {
            Self::CloudModelNotAllowed => "decision.cloud_model_not_allowed",
            Self::InvalidRequest => "decision.invalid_request",
            Self::InvalidQuestionName => "decision.invalid_question_name",
            Self::InvalidQuestion => "decision.invalid_question",
            Self::RequestTooLarge => "decision.request_too_large",
            Self::InvalidClientConfig => "decision.invalid_client_config",
            Self::Transport => "decision.transport",
            Self::HttpStatus(_) => "decision.http_status",
            Self::InvalidResponse => "decision.invalid_response",
            Self::InvalidPolicy => "decision.invalid_policy",
            Self::UnsupportedCapability(_) => "decision.unsupported_capability",
        }
    }
}

impl fmt::Display for DecisionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::CloudModelNotAllowed => {
                "Ollama Cloud models are not allowed by local-only policy"
            }
            Self::InvalidRequest => "invalid System One request",
            Self::InvalidQuestionName => "invalid System One question name",
            Self::InvalidQuestion => "invalid System One question criteria",
            Self::RequestTooLarge => "System One request exceeds the local size limit",
            Self::InvalidClientConfig => "invalid Ollama client configuration",
            Self::Transport => "Ollama System One transport failed",
            Self::HttpStatus(_) => "Ollama System One returned an HTTP error",
            Self::InvalidResponse => "invalid System One response",
            Self::InvalidPolicy => "invalid decision policy thresholds",
            Self::UnsupportedCapability(capability) => {
                return write!(
                    formatter,
                    "decision capability is unsupported: {capability}"
                );
            }
        };
        formatter.write_str(message)
    }
}

impl std::error::Error for DecisionError {}
