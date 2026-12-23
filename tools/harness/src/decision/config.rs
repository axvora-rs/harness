//! Resource limits and routing settings for a local decision endpoint.

use std::collections::BTreeMap;
use std::time::Duration;

use super::{DEFAULT_MAX_RESPONSE_BYTES, DEFAULT_TIMEOUT};

/// Local decision provider selected at runtime.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DecisionBackend {
    /// Ollama native typed-decision API.
    #[default]
    Ollama,
    /// Unsloth OpenAI-compatible chat API with validated structured output.
    Unsloth,
}

/// Provenance of confidence values returned in a decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfidenceProvenance {
    /// Provider-native confidence based on its decision endpoint.
    Native,
    /// Model-reported confidence obtained through structured chat output.
    ModelReported,
}

/// Resource limits and routing settings for a local decision endpoint.
#[derive(Clone, Debug)]
pub struct DecisionConfig {
    pub(super) backend: DecisionBackend,
    pub(super) endpoint: String,
    pub(super) timeout: Duration,
    pub(super) max_response_bytes: usize,
    pub(super) api_key: Option<String>,
    pub(super) model_mapping: BTreeMap<String, String>,
}

impl Default for DecisionConfig {
    fn default() -> Self {
        Self {
            backend: DecisionBackend::Ollama,
            endpoint: "http://127.0.0.1:11434".to_owned(),
            timeout: DEFAULT_TIMEOUT,
            max_response_bytes: DEFAULT_MAX_RESPONSE_BYTES,
            api_key: None,
            model_mapping: BTreeMap::new(),
        }
    }
}

impl DecisionConfig {
    /// Select a decision provider without changing call sites.
    #[must_use]
    pub fn with_backend(mut self, backend: DecisionBackend) -> Self {
        self.backend = backend;
        self
    }

    /// Set a loopback Ollama URL such as `http://127.0.0.1:11434`.
    #[must_use]
    pub fn with_endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = endpoint.into();
        self
    }

    /// Set the maximum duration for the full request, including reading its body.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Set the response body cap. Values above 8 MiB are rejected by `new`.
    #[must_use]
    pub fn with_max_response_bytes(mut self, max_response_bytes: usize) -> Self {
        self.max_response_bytes = max_response_bytes;
        self
    }

    /// Set an optional bearer credential for OpenAI-compatible services.
    #[must_use]
    pub fn with_api_key(mut self, api_key: impl Into<String>) -> Self {
        self.api_key = Some(api_key.into());
        self
    }

    /// Map an application model alias to the configured provider's model ID.
    #[must_use]
    pub fn with_model_mapping(
        mut self,
        alias: impl Into<String>,
        model: impl Into<String>,
    ) -> Self {
        self.model_mapping.insert(alias.into(), model.into());
        self
    }
}

/// Backward-compatible name for provider-neutral decision settings.
pub type OllamaDecisionConfig = DecisionConfig;
