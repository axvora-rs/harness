//! Resource limits and routing settings for a local inference API.

use std::collections::BTreeMap;
use std::time::Duration;

use super::{DEFAULT_MAX_RESPONSE_BYTES, DEFAULT_TIMEOUT};

/// Local inference protocol selected at runtime.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InferenceBackend {
    /// Ollama's native HTTP API.
    #[default]
    Ollama,
    /// Unsloth's OpenAI-compatible HTTP API.
    Unsloth,
}

/// Resource limits and routing settings for a local inference API.
#[derive(Clone)]
pub struct InferenceConfig {
    pub(super) backend: InferenceBackend,
    pub(super) endpoint: String,
    pub(super) timeout: Duration,
    pub(super) max_response_bytes: usize,
    pub(super) api_key: Option<String>,
    pub(super) model_mapping: BTreeMap<String, String>,
}

impl Default for InferenceConfig {
    fn default() -> Self {
        Self {
            backend: InferenceBackend::Ollama,
            endpoint: "http://127.0.0.1:11434".to_owned(),
            timeout: DEFAULT_TIMEOUT,
            max_response_bytes: DEFAULT_MAX_RESPONSE_BYTES,
            api_key: None,
            model_mapping: BTreeMap::new(),
        }
    }
}

impl InferenceConfig {
    /// Select Ollama or Unsloth without changing request call sites.
    #[must_use]
    pub fn with_backend(mut self, backend: InferenceBackend) -> Self {
        self.backend = backend;
        self
    }

    /// Set the loopback base URL for the selected service.
    #[must_use]
    pub fn with_endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = endpoint.into();
        self
    }

    /// Set the total request deadline, including response reading.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Set a response-body cap. The maximum accepted value is 32 MiB.
    #[must_use]
    pub fn with_max_response_bytes(mut self, bytes: usize) -> Self {
        self.max_response_bytes = bytes;
        self
    }

    /// Set an optional bearer credential for OpenAI-compatible services.
    #[must_use]
    pub fn with_api_key(mut self, api_key: impl Into<String>) -> Self {
        self.api_key = Some(api_key.into());
        self
    }

    /// Map stable application model names to provider-specific model IDs.
    #[must_use]
    pub fn with_model_mapping(
        mut self,
        alias: impl Into<String>,
        model_id: impl Into<String>,
    ) -> Self {
        self.model_mapping.insert(alias.into(), model_id.into());
        self
    }
}

/// Backward-compatible name for the provider-configurable inference settings.
pub type OllamaConfig = InferenceConfig;
