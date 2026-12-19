//! Bounded access to local Ollama and Unsloth inference APIs.
//!
//! Returned model text and embeddings are untrusted data. This client never
//! grants tools, permissions, or application authority based on model output.

use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::endpoint::is_loopback_http_endpoint;
use crate::model_id::is_cloud_ollama_model;

const MAX_TIMEOUT: Duration = Duration::from_secs(600);
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);
const DEFAULT_MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
const MAX_RESPONSE_BYTES: usize = 32 * 1024 * 1024;
const MAX_INPUT_BYTES: usize = 2 * 1024 * 1024;
const MAX_MESSAGES: usize = 128;
const MAX_EMBEDDINGS: usize = 32;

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
    backend: InferenceBackend,
    endpoint: String,
    timeout: Duration,
    max_response_bytes: usize,
    api_key: Option<String>,
    model_mapping: BTreeMap<String, String>,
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

/// Bounded local inference client. Remote endpoints are rejected by default.
#[derive(Clone)]
pub struct InferenceClient {
    agent: ureq::Agent,
    backend: InferenceBackend,
    endpoint: String,
    max_response_bytes: usize,
    api_key: Option<String>,
    model_mapping: BTreeMap<String, String>,
}

/// Backward-compatible name for the provider-configurable inference client.
pub type OllamaClient = InferenceClient;

impl InferenceClient {
    /// Construct a client after validating loopback address and resource limits.
    pub fn new(config: InferenceConfig) -> Result<Self, InferenceError> {
        if !is_loopback_http_endpoint(&config.endpoint)
            || config.timeout.is_zero()
            || config.timeout > MAX_TIMEOUT
            || config.max_response_bytes == 0
            || config.max_response_bytes > MAX_RESPONSE_BYTES
            || config.api_key.as_ref().is_some_and(|key| {
                key.is_empty()
                    || key.len() > 4096
                    || key.bytes().any(|byte| byte.is_ascii_control())
            })
            || config.model_mapping.iter().any(|(alias, model)| {
                alias.trim().is_empty() || alias.len() > 256 || validate_model(model).is_err()
            })
        {
            return Err(InferenceError::InvalidClientConfig);
        }

        let client_config = ureq::Agent::config_builder()
            .timeout_global(Some(config.timeout))
            .proxy(None)
            .max_redirects(0)
            .build();
        Ok(Self {
            agent: client_config.into(),
            backend: config.backend,
            endpoint: config.endpoint.trim_end_matches('/').to_owned(),
            max_response_bytes: config.max_response_bytes,
            api_key: config.api_key,
            model_mapping: config.model_mapping,
        })
    }

    /// Read installed-model capabilities, license, and model metadata.
    pub fn show(&self, request: &ShowRequest) -> Result<ShowResponse, InferenceError> {
        validate_model(&request.model)?;
        let model = self.resolve_model(&request.model);
        match self.backend {
            InferenceBackend::Ollama => self.post(
                "/api/show",
                &ShowRequest {
                    model: model.clone(),
                    verbose: request.verbose,
                },
            ),
            InferenceBackend::Unsloth => {
                let value: Value = self.get("/v1/models")?;
                let value = value
                    .get("data")
                    .and_then(Value::as_array)
                    .and_then(|models| {
                        models
                            .iter()
                            .find(|item| item.get("id").and_then(Value::as_str) == Some(&model))
                    })
                    .cloned()
                    .ok_or(InferenceError::InvalidResponse)?;
                Ok(ShowResponse {
                    details: value.get("id").cloned().unwrap_or(Value::Null),
                    model_info: BTreeMap::from([("raw".to_owned(), value)]),
                    capabilities: Vec::new(),
                    license: None,
                    requires: None,
                    modified_at: None,
                })
            }
        }
    }

    /// Generate one bounded, non-streaming chat response.
    pub fn chat(&self, request: &ChatRequest) -> Result<ChatResponse, InferenceError> {
        request.validate()?;
        let model = self.resolve_model(&request.model);
        let mut response: ChatResponse = match self.backend {
            InferenceBackend::Ollama => self.post(
                "/api/chat",
                &ChatRequest {
                    model: model.clone(),
                    messages: request.messages.clone(),
                    options: request.options.clone(),
                    stream: request.stream,
                },
            )?,
            InferenceBackend::Unsloth => {
                let body = json!({
                    "model": model.clone(),
                    "messages": request.messages,
                    "max_tokens": request.options.num_predict,
                    "temperature": request.options.temperature,
                    "stream": false,
                });
                let response: OpenAiChatResponse =
                    self.post_value("/v1/chat/completions", &body)?;
                let choice = response
                    .choices
                    .into_iter()
                    .next()
                    .ok_or(InferenceError::InvalidResponse)?;
                ChatResponse {
                    model: model.clone(),
                    message: choice.message,
                    done: true,
                    prompt_eval_count: response
                        .usage
                        .as_ref()
                        .and_then(|usage| usage.prompt_tokens),
                    eval_count: response
                        .usage
                        .as_ref()
                        .and_then(|usage| usage.completion_tokens),
                    total_duration: None,
                    load_duration: None,
                }
            }
        };
        if response.model != model || !response.done {
            return Err(OllamaError::InvalidResponse);
        }
        response.model = request.model.clone();
        Ok(response)
    }

    /// Generate one bounded, non-streaming completion.
    pub fn generate(&self, request: &GenerateRequest) -> Result<GenerateResponse, InferenceError> {
        request.validate()?;
        let model = self.resolve_model(&request.model);
        let mut response: GenerateResponse = match self.backend {
            InferenceBackend::Ollama => self.post(
                "/api/generate",
                &GenerateRequest {
                    model: model.clone(),
                    prompt: request.prompt.clone(),
                    options: request.options.clone(),
                    stream: request.stream,
                },
            )?,
            InferenceBackend::Unsloth => {
                let response = self.chat(&ChatRequest {
                    model: request.model.clone(),
                    messages: vec![ChatMessage {
                        role: ChatRole::User,
                        content: request.prompt.clone(),
                    }],
                    options: request.options.clone(),
                    stream: false,
                })?;
                GenerateResponse {
                    model: response.model,
                    response: response.message.content,
                    done: response.done,
                    prompt_eval_count: response.prompt_eval_count,
                    eval_count: response.eval_count,
                    total_duration: response.total_duration,
                    load_duration: response.load_duration,
                }
            }
        };
        if response.model != model || !response.done {
            return Err(OllamaError::InvalidResponse);
        }
        response.model = request.model.clone();
        Ok(response)
    }

    /// Generate embeddings without silently truncating inputs.
    pub fn embed(&self, request: &EmbedRequest) -> Result<EmbedResponse, InferenceError> {
        request.validate()?;
        let model = self.resolve_model(&request.model);
        let mut response: EmbedResponse = match self.backend {
            InferenceBackend::Ollama => self.post(
                "/api/embed",
                &EmbedRequest {
                    model: model.clone(),
                    input: request.input.clone(),
                    truncate: request.truncate,
                },
            )?,
            InferenceBackend::Unsloth => {
                let body = json!({"model": model.clone(), "input": request.input});
                let response: OpenAiEmbeddingResponse = self.post_value("/v1/embeddings", &body)?;
                let mut vectors = vec![None; request.input.len()];
                for item in response.data {
                    let slot = vectors
                        .get_mut(item.index)
                        .ok_or(InferenceError::InvalidResponse)?;
                    if slot.replace(item.embedding).is_some() {
                        return Err(InferenceError::InvalidResponse);
                    }
                }
                EmbedResponse {
                    model: model.clone(),
                    embeddings: vectors
                        .into_iter()
                        .collect::<Option<Vec<_>>>()
                        .ok_or(InferenceError::InvalidResponse)?,
                    prompt_eval_count: None,
                    total_duration: None,
                    load_duration: None,
                }
            }
        };
        if response.model != model
            || response.embeddings.len() != request.input.len()
            || response.embeddings.is_empty()
            || response.embeddings.iter().any(|embedding| {
                embedding.is_empty() || embedding.iter().any(|value| !value.is_finite())
            })
        {
            return Err(OllamaError::InvalidResponse);
        }
        response.model = request.model.clone();
        Ok(response)
    }

    /// Return the models currently loaded in Ollama, including reported memory.
    pub fn running_models(&self) -> Result<RunningModelsResponse, InferenceError> {
        if self.backend == InferenceBackend::Unsloth {
            return Err(InferenceError::UnsupportedCapability("running_models"));
        }
        let response = self
            .agent
            .get(&format!("{}/api/ps", self.endpoint))
            .call()
            .map_err(map_transport_error)?;
        let bytes = response
            .into_body()
            .with_config()
            .limit(self.max_response_bytes as u64)
            .read_to_vec()
            .map_err(|_| InferenceError::InvalidResponse)?;
        serde_json::from_slice(&bytes).map_err(|_| InferenceError::InvalidResponse)
    }

    fn resolve_model(&self, requested: &str) -> String {
        self.model_mapping
            .get(requested)
            .cloned()
            .unwrap_or_else(|| requested.to_owned())
    }

    fn get<TResponse>(&self, path: &str) -> Result<TResponse, InferenceError>
    where
        TResponse: for<'de> Deserialize<'de>,
    {
        let mut request = self.agent.get(&format!("{}{path}", self.endpoint));
        if let Some(api_key) = &self.api_key {
            request = request.header("authorization", &format!("Bearer {api_key}"));
        }
        let response = request.call().map_err(map_transport_error)?;
        let bytes = response
            .into_body()
            .with_config()
            .limit(self.max_response_bytes as u64)
            .read_to_vec()
            .map_err(|_| InferenceError::InvalidResponse)?;
        serde_json::from_slice(&bytes).map_err(|_| InferenceError::InvalidResponse)
    }

    fn post_value<TResponse>(&self, path: &str, body: &Value) -> Result<TResponse, InferenceError>
    where
        TResponse: for<'de> Deserialize<'de>,
    {
        let body = serde_json::to_vec(body).map_err(|_| InferenceError::InvalidRequest)?;
        if body.len() > MAX_INPUT_BYTES {
            return Err(InferenceError::RequestTooLarge);
        }
        let mut request = self
            .agent
            .post(&format!("{}{path}", self.endpoint))
            .header("content-type", "application/json");
        if let Some(api_key) = &self.api_key {
            request = request.header("authorization", &format!("Bearer {api_key}"));
        }
        let response = request.send(&body).map_err(map_transport_error)?;
        let bytes = response
            .into_body()
            .with_config()
            .limit(self.max_response_bytes as u64)
            .read_to_vec()
            .map_err(|_| InferenceError::InvalidResponse)?;
        serde_json::from_slice(&bytes).map_err(|_| InferenceError::InvalidResponse)
    }

    fn post<TRequest, TResponse>(
        &self,
        path: &str,
        request: &TRequest,
    ) -> Result<TResponse, InferenceError>
    where
        TRequest: Serialize,
        TResponse: for<'de> Deserialize<'de>,
    {
        let body = serde_json::to_vec(request).map_err(|_| InferenceError::InvalidRequest)?;
        if body.len() > MAX_INPUT_BYTES {
            return Err(InferenceError::RequestTooLarge);
        }
        let mut request_builder = self
            .agent
            .post(&format!("{}{path}", self.endpoint))
            .header("content-type", "application/json");
        if let Some(api_key) = &self.api_key {
            request_builder = request_builder.header("authorization", &format!("Bearer {api_key}"));
        }
        let response = request_builder.send(&body).map_err(map_transport_error)?;
        let bytes = response
            .into_body()
            .with_config()
            .limit(self.max_response_bytes as u64)
            .read_to_vec()
            .map_err(|_| InferenceError::InvalidResponse)?;
        serde_json::from_slice(&bytes).map_err(|_| InferenceError::InvalidResponse)
    }
}

/// Request for `POST /api/show`.
#[derive(Clone, Debug, Serialize)]
pub struct ShowRequest {
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verbose: Option<bool>,
}

/// Model metadata returned by `POST /api/show`.
#[derive(Clone, Debug, Deserialize)]
pub struct ShowResponse {
    pub details: Value,
    #[serde(default)]
    pub model_info: BTreeMap<String, Value>,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub license: Option<String>,
    #[serde(default)]
    pub requires: Option<String>,
    #[serde(default)]
    pub modified_at: Option<String>,
}

/// One chat message. Message content is untrusted input or model output.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatMessage {
    pub role: ChatRole,
    pub content: String,
}

/// Roles supported by Ollama's `/api/chat` endpoint.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ChatRole {
    System,
    User,
    Assistant,
    Tool,
}

/// Explicitly bounded generation parameters.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct GenerationOptions {
    /// Maximum generated tokens, between 1 and 32,768.
    pub num_predict: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
}

impl Default for GenerationOptions {
    fn default() -> Self {
        Self {
            num_predict: 1024,
            temperature: None,
        }
    }
}

impl GenerationOptions {
    fn validate(&self) -> Result<(), OllamaError> {
        if self.num_predict == 0
            || self.num_predict > 32_768
            || self.temperature.is_some_and(|temperature| {
                !temperature.is_finite() || !(0.0..=2.0).contains(&temperature)
            })
        {
            return Err(OllamaError::InvalidRequest);
        }
        Ok(())
    }
}

/// Request for non-streaming `POST /api/chat`.
#[derive(Clone, Debug, Serialize)]
pub struct ChatRequest {
    pub model: String,
    pub messages: Vec<ChatMessage>,
    pub options: GenerationOptions,
    pub stream: bool,
}

impl ChatRequest {
    fn validate(&self) -> Result<(), OllamaError> {
        validate_model(&self.model)?;
        self.options.validate()?;
        if self.stream
            || self.messages.is_empty()
            || self.messages.len() > MAX_MESSAGES
            || self
                .messages
                .iter()
                .any(|message| message.content.trim().is_empty())
            || total_message_bytes(&self.messages)? > MAX_INPUT_BYTES
        {
            return Err(OllamaError::InvalidRequest);
        }
        Ok(())
    }
}

/// Chat message returned from Ollama.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct ChatResponseMessage {
    pub role: ChatRole,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub thinking: Option<String>,
}

/// Usage-bearing response from `POST /api/chat`.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct ChatResponse {
    pub model: String,
    pub message: ChatResponseMessage,
    pub done: bool,
    #[serde(default)]
    pub prompt_eval_count: Option<u64>,
    #[serde(default)]
    pub eval_count: Option<u64>,
    #[serde(default)]
    pub total_duration: Option<u64>,
    #[serde(default)]
    pub load_duration: Option<u64>,
}

/// Request for non-streaming `POST /api/generate`.
#[derive(Clone, Debug, Serialize)]
pub struct GenerateRequest {
    pub model: String,
    pub prompt: String,
    pub options: GenerationOptions,
    pub stream: bool,
}

impl GenerateRequest {
    fn validate(&self) -> Result<(), OllamaError> {
        validate_model(&self.model)?;
        self.options.validate()?;
        if self.stream || self.prompt.trim().is_empty() || self.prompt.len() > MAX_INPUT_BYTES {
            return Err(OllamaError::InvalidRequest);
        }
        Ok(())
    }
}

/// Usage-bearing response from `POST /api/generate`.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct GenerateResponse {
    pub model: String,
    pub response: String,
    pub done: bool,
    #[serde(default)]
    pub prompt_eval_count: Option<u64>,
    #[serde(default)]
    pub eval_count: Option<u64>,
    #[serde(default)]
    pub total_duration: Option<u64>,
    #[serde(default)]
    pub load_duration: Option<u64>,
}

/// Request for `POST /api/embed`; truncation is disabled to fail on oversized input.
#[derive(Clone, Debug, Serialize)]
pub struct EmbedRequest {
    pub model: String,
    pub input: Vec<String>,
    pub truncate: bool,
}

impl EmbedRequest {
    fn validate(&self) -> Result<(), OllamaError> {
        validate_model(&self.model)?;
        if self.input.is_empty()
            || self.input.len() > MAX_EMBEDDINGS
            || self.truncate
            || self.input.iter().any(|input| input.trim().is_empty())
            || total_string_bytes(&self.input)? > MAX_INPUT_BYTES
        {
            return Err(OllamaError::InvalidRequest);
        }
        Ok(())
    }
}

/// Response from `POST /api/embed`.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct EmbedResponse {
    pub model: String,
    pub embeddings: Vec<Vec<f32>>,
    #[serde(default)]
    pub prompt_eval_count: Option<u64>,
    #[serde(default)]
    pub total_duration: Option<u64>,
    #[serde(default)]
    pub load_duration: Option<u64>,
}

/// Models currently loaded in Ollama, including runtime-reported memory.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct RunningModelsResponse {
    pub models: Vec<RunningModel>,
}

/// One currently loaded model.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct RunningModel {
    pub name: String,
    pub size: u64,
    #[serde(default)]
    pub size_vram: Option<u64>,
    #[serde(default)]
    pub context_length: Option<u64>,
    #[serde(default)]
    pub runner: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct OpenAiChatResponse {
    choices: Vec<OpenAiChatChoice>,
    #[serde(default)]
    usage: Option<OpenAiUsage>,
}

#[derive(Clone, Debug, Deserialize)]
struct OpenAiChatChoice {
    message: ChatResponseMessage,
}

#[derive(Clone, Debug, Deserialize)]
struct OpenAiUsage {
    prompt_tokens: Option<u64>,
    completion_tokens: Option<u64>,
}

#[derive(Clone, Debug, Deserialize)]
struct OpenAiEmbeddingResponse {
    data: Vec<OpenAiEmbedding>,
}

#[derive(Clone, Debug, Deserialize)]
struct OpenAiEmbedding {
    index: usize,
    embedding: Vec<f32>,
}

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

fn validate_model(model: &str) -> Result<(), OllamaError> {
    if is_cloud_ollama_model(model) {
        return Err(OllamaError::CloudModelNotAllowed);
    }
    if model.trim().is_empty() || model.len() > 256 {
        return Err(OllamaError::InvalidRequest);
    }
    Ok(())
}

fn total_message_bytes(messages: &[ChatMessage]) -> Result<usize, OllamaError> {
    messages.iter().try_fold(0usize, |total, message| {
        total
            .checked_add(message.content.len())
            .ok_or(OllamaError::RequestTooLarge)
    })
}

fn total_string_bytes(values: &[String]) -> Result<usize, OllamaError> {
    values.iter().try_fold(0usize, |total, value| {
        total
            .checked_add(value.len())
            .ok_or(OllamaError::RequestTooLarge)
    })
}

fn map_transport_error(error: ureq::Error) -> OllamaError {
    match error {
        ureq::Error::StatusCode(status) => OllamaError::HttpStatus(status),
        _ => OllamaError::Transport,
    }
}
