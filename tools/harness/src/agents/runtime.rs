//! Minimal provider-neutral runtime contract.
//!
//! A runtime is an autonomous agent executor, not an inference API. Inference
//! providers implement chat/completion endpoints; runtimes own sessions,
//! workspaces, process supervision, and structured events.

use std::{error::Error, fmt, path::PathBuf, time::Duration};

use serde::{Deserialize, Serialize};

use crate::contracts::Capability;

use super::{
    descriptor::{DataClassification, HealthReason, RuntimeDescriptor, RuntimeHealth},
    ids::{AgentId, ModelId, RuntimeId},
};

/// Session intent expressed without an adapter's vocabulary.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum SessionRequest {
    #[default]
    New,
    Resume(String),
    Fork(String),
}

/// Token and cost usage. Unknown is distinct from zero.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Usage {
    #[default]
    Unknown,
    Reported {
        input_tokens: u64,
        output_tokens: u64,
        cost: Option<f64>,
    },
}

/// Observable result of one finished execution.
#[derive(Clone, Debug, PartialEq)]
pub struct ExecutionOutcome {
    pub success: bool,
    pub exit_code: Option<i32>,
    pub session_id: Option<String>,
    pub text: String,
    pub usage: Usage,
    pub event_count: usize,
}

/// A fully resolved request to execute one agent.
///
/// `Debug` is intentionally not derived: the prompt is sensitive.
#[derive(Clone)]
pub struct ExecutionRequest {
    pub agent: AgentId,
    pub runtime: RuntimeId,
    pub model: ModelId,
    pub prompt: String,
    pub project_root: PathBuf,
    pub profile: Option<String>,
    pub session: SessionRequest,
    /// Ask the runtime to create its own worktree.
    pub worktree: bool,
    /// The caller already placed this execution in an isolated workspace.
    pub isolated_workspace: bool,
    pub timeout: Duration,
    pub max_output_bytes: usize,
    pub data_classification: DataClassification,
    /// Adapter-specific task scope produced by adaptive routing. `None` means
    /// the adapter's deny-by-default minimal surface.
    pub scope: Option<crate::opencode::TaskScope>,
}

/// Workspace boundary selected for an execution.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceIsolation {
    Shared,
    GitWorktree,
}

/// Validated, displayable execution plan. The prompt is deliberately excluded.
#[derive(Clone)]
pub struct ExecutionPlan {
    pub runtime: RuntimeId,
    pub agent: AgentId,
    pub model: ModelId,
    pub provider: String,
    pub external: bool,
    pub isolation: WorkspaceIsolation,
    pub timeout: Duration,
    pub max_output_bytes: usize,
    pub arguments: Vec<String>,
}

impl fmt::Debug for ExecutionPlan {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ExecutionPlan")
            .field("runtime", &self.runtime)
            .field("agent", &self.agent)
            .field("model", &self.model)
            .field("provider", &self.provider)
            .field("external", &self.external)
            .field("isolation", &self.isolation)
            .field("timeout", &self.timeout)
            .field("max_output_bytes", &self.max_output_bytes)
            .field("arguments", &self.arguments)
            .finish()
    }
}

impl serde::Serialize for ExecutionPlan {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        self.view().serialize(serializer)
    }
}

impl ExecutionPlan {
    /// Redacted, serializable view for CLI output.
    pub fn view(&self) -> ExecutionPlanView<'_> {
        ExecutionPlanView {
            runtime: &self.runtime,
            agent: &self.agent,
            model: &self.model,
            provider: &self.provider,
            external: self.external,
            isolation: self.isolation,
            timeout_secs: self.timeout.as_secs(),
            max_output_bytes: self.max_output_bytes,
            arguments: &self.arguments,
        }
    }
}

/// Borrowed plan view that never includes the prompt.
#[derive(Serialize)]
pub struct ExecutionPlanView<'a> {
    pub runtime: &'a RuntimeId,
    pub agent: &'a AgentId,
    pub model: &'a ModelId,
    pub provider: &'a str,
    pub external: bool,
    pub isolation: WorkspaceIsolation,
    pub timeout_secs: u64,
    pub max_output_bytes: usize,
    pub arguments: &'a [String],
}

/// A launched, supervised execution.
pub trait RunningExecution {
    fn try_wait(&mut self) -> Result<Option<ExecutionOutcome>, RuntimeError>;
    fn wait(&mut self) -> Result<ExecutionOutcome, RuntimeError>;
    fn cancel(&mut self) -> Result<(), RuntimeError>;
}

/// One provider-neutral runtime adapter.
pub trait AgentRuntime {
    fn descriptor(&self) -> RuntimeDescriptor;
    fn health(&self) -> RuntimeHealth;

    /// Enumerate models natively. Adapters without discovery return an
    /// explicit unsupported error instead of an empty list.
    fn discover_models(&self) -> Result<Vec<ModelId>, RuntimeError> {
        Err(RuntimeError::DiscoveryUnsupported("models"))
    }

    /// Enumerate agent profiles natively.
    fn discover_agents(&self) -> Result<Vec<AgentId>, RuntimeError> {
        Err(RuntimeError::DiscoveryUnsupported("agents"))
    }

    /// Validate a request and produce structured arguments for display.
    fn plan(&self, request: &ExecutionRequest) -> Result<ExecutionPlan, RuntimeError>;

    /// Launch a supervised execution after repeating all plan-time checks.
    fn launch(&self, request: ExecutionRequest) -> Result<Box<dyn RunningExecution>, RuntimeError>;
}

/// Typed runtime failures. Messages never include prompts or credentials.
pub enum RuntimeError {
    UnsupportedRuntimeKind(String),
    UnsupportedProvider(String),
    UnauthorizedProvider(String),
    DataClassificationDenied {
        classification: DataClassification,
        maximum: DataClassification,
    },
    UnsupportedCapability(Capability),
    DiscoveryUnsupported(&'static str),
    DiscoveryFailed(&'static str),
    HealthUnavailable(HealthReason),
    InvalidConfiguration(String),
    InvalidRequest(String),
    TimedOut,
    Cancelled,
    CleanupFailed,
    Adapter {
        operation: &'static str,
        source: Box<dyn Error + Send + Sync>,
    },
}

impl RuntimeError {
    pub fn adapter(operation: &'static str, source: impl Error + Send + Sync + 'static) -> Self {
        Self::Adapter {
            operation,
            source: Box::new(source),
        }
    }
}

impl fmt::Display for RuntimeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedRuntimeKind(kind) => {
                write!(formatter, "no executable adapter for runtime kind '{kind}'")
            }
            Self::UnsupportedProvider(provider) => {
                write!(
                    formatter,
                    "provider '{provider}' is not supported by this adapter"
                )
            }
            Self::UnauthorizedProvider(provider) => {
                write!(
                    formatter,
                    "provider '{provider}' is not authorized by runtime policy"
                )
            }
            Self::DataClassificationDenied {
                classification,
                maximum,
            } => write!(
                formatter,
                "data classification '{}' exceeds the external maximum '{}'",
                classification.as_str(),
                maximum.as_str()
            ),
            Self::UnsupportedCapability(capability) => {
                write!(
                    formatter,
                    "runtime does not support capability {capability:?}"
                )
            }
            Self::DiscoveryUnsupported(inventory) => {
                write!(
                    formatter,
                    "{inventory} discovery is not supported by this runtime"
                )
            }
            Self::DiscoveryFailed(inventory) => {
                write!(formatter, "{inventory} discovery failed")
            }
            Self::HealthUnavailable(reason) => formatter.write_str(reason.as_str()),
            Self::InvalidConfiguration(detail) => {
                write!(formatter, "invalid runtime configuration: {detail}")
            }
            Self::InvalidRequest(detail) => {
                write!(formatter, "invalid execution request: {detail}")
            }
            Self::TimedOut => formatter.write_str("execution exceeded its deadline"),
            Self::Cancelled => formatter.write_str("execution was cancelled"),
            Self::CleanupFailed => formatter.write_str("could not confirm subprocess cleanup"),
            Self::Adapter { operation, source } => {
                write!(formatter, "{operation} failed: {source}")
            }
        }
    }
}

impl fmt::Debug for RuntimeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, formatter)
    }
}

impl Error for RuntimeError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Adapter { source, .. } => Some(source.as_ref()),
            _ => None,
        }
    }
}
