//! Bounded access to local Ollama and Unsloth inference APIs.
//!
//! Returned model text and embeddings are untrusted data. This client never
//! grants tools, permissions, or application authority based on model output.
//!
//! Layout: this module holds the client; `config` holds provider settings,
//! `wire` the bounded request/response types, and `error` the safe error
//! classes.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::endpoint::is_loopback_http_endpoint;

mod config;
mod error;
mod wire;

pub use config::{InferenceBackend, InferenceConfig, OllamaConfig};
pub use error::{InferenceError, OllamaError};
pub use wire::{
    ChatMessage, ChatRequest, ChatResponse, ChatResponseMessage, ChatRole, EmbedRequest,
    EmbedResponse, GenerateRequest, GenerateResponse, GenerationOptions, RunningModel,
    RunningModelsResponse, ShowRequest, ShowResponse,
};

use wire::{OpenAiChatResponse, OpenAiEmbeddingResponse, validate_model};

const MAX_TIMEOUT: Duration = Duration::from_secs(600);
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);
const DEFAULT_MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
const MAX_RESPONSE_BYTES: usize = 32 * 1024 * 1024;
const MAX_INPUT_BYTES: usize = 2 * 1024 * 1024;
const MAX_MESSAGES: usize = 128;
const MAX_EMBEDDINGS: usize = 32;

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

fn map_transport_error(error: ureq::Error) -> OllamaError {
    match error {
        ureq::Error::StatusCode(status) => OllamaError::HttpStatus(status),
        _ => OllamaError::Transport,
    }
}
