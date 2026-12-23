//! Provider-neutral request/response wire types and their validation.
//!
//! Model text and embeddings are untrusted data: they are bounded and
//! validated here, and never grant tools or authority.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{MAX_EMBEDDINGS, MAX_INPUT_BYTES, MAX_MESSAGES, OllamaError};
use crate::model_id::is_cloud_ollama_model;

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
    pub(super) fn validate(&self) -> Result<(), OllamaError> {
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
    pub(super) fn validate(&self) -> Result<(), OllamaError> {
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
    pub(super) fn validate(&self) -> Result<(), OllamaError> {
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
    pub(super) fn validate(&self) -> Result<(), OllamaError> {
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
pub(super) struct OpenAiChatResponse {
    pub(super) choices: Vec<OpenAiChatChoice>,
    #[serde(default)]
    pub(super) usage: Option<OpenAiUsage>,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct OpenAiChatChoice {
    pub(super) message: ChatResponseMessage,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct OpenAiUsage {
    pub(super) prompt_tokens: Option<u64>,
    pub(super) completion_tokens: Option<u64>,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct OpenAiEmbeddingResponse {
    pub(super) data: Vec<OpenAiEmbedding>,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct OpenAiEmbedding {
    pub(super) index: usize,
    pub(super) embedding: Vec<f32>,
}

pub(super) fn validate_model(model: &str) -> Result<(), OllamaError> {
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
