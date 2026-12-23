//! Session, data-routing, and resource configuration for one OpenCode run.

use std::path::PathBuf;
use std::time::Duration;

use super::error::OpenCodeError;
use super::scope::TaskScope;
use super::{DEFAULT_BINARY, DEFAULT_MAX_OUTPUT_BYTES, DEFAULT_TIMEOUT};

/// How a run uses an OpenCode session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SessionAction {
    /// Ask OpenCode to create a fresh session.
    #[default]
    New,
    /// Resume an explicitly named session.
    Resume(String),
    /// Fork an explicitly named session before continuing it.
    Fork(String),
}

/// Data-routing policy for a model execution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenCodeDataPolicy {
    /// Pin the selected model to the local Ollama loopback endpoint.
    LocalOllama,
    /// Pin the selected model to a configured local Unsloth endpoint.
    LocalUnsloth,
    /// Explicitly use the caller's installed OpenCode provider configuration.
    ///
    /// This is an authorization decision made by the caller after checking a
    /// provider allowlist and the task's data classification. The adapter
    /// inherits the caller's OpenCode environment so provider credentials keep
    /// working; it never reads, copies, or writes credentials itself.
    ExternalAuthorized,
}

/// Configuration for one explicit OpenCode model and project directory.
#[derive(Clone, Debug)]
pub struct OpenCodeConfig {
    pub(super) binary: PathBuf,
    pub(super) project_root: PathBuf,
    pub(super) model: String,
    pub(super) endpoint: String,
    pub(super) data_policy: Option<OpenCodeDataPolicy>,
    pub(super) external_provider: Option<String>,
    pub(super) agent: Option<String>,
    pub(super) session: SessionAction,
    pub(super) worktree: bool,
    pub(super) timeout: Duration,
    pub(super) max_output_bytes: usize,
    /// Bounded capability surface for this run. `None` means the adapter's
    /// minimal default: no skills, MCP servers, plugins, or native tools.
    pub(super) scope: Option<TaskScope>,
}

impl Default for OpenCodeConfig {
    fn default() -> Self {
        Self {
            binary: PathBuf::from(DEFAULT_BINARY),
            project_root: PathBuf::from("."),
            model: String::new(),
            endpoint: "http://127.0.0.1:11434".to_owned(),
            data_policy: None,
            external_provider: None,
            agent: None,
            session: SessionAction::New,
            worktree: false,
            timeout: DEFAULT_TIMEOUT,
            max_output_bytes: DEFAULT_MAX_OUTPUT_BYTES,
            scope: None,
        }
    }
}

impl OpenCodeConfig {
    /// Select the OpenCode executable. Defaults to `opencode` from `PATH`.
    #[must_use]
    pub fn with_binary(mut self, binary: impl Into<PathBuf>) -> Self {
        self.binary = binary.into();
        self
    }

    /// Set the project directory used as the subprocess working directory.
    #[must_use]
    pub fn with_project_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.project_root = root.into();
        self
    }

    /// Require an explicit OpenCode model identifier such as `ollama/model`.
    #[must_use]
    pub fn with_model(mut self, model: impl Into<String>) -> Self {
        self.model = model.into();
        self
    }

    /// Set a loopback OpenAI-compatible base URL.
    #[must_use]
    pub fn with_endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = endpoint.into();
        self
    }

    /// Require a verified provider boundary before a prompt can be launched.
    #[must_use]
    pub fn with_data_policy(mut self, policy: OpenCodeDataPolicy) -> Self {
        self.data_policy = Some(policy);
        self
    }

    /// Name the external provider authorized for
    /// [`OpenCodeDataPolicy::ExternalAuthorized`].
    #[must_use]
    pub fn with_external_provider(mut self, provider: impl Into<String>) -> Self {
        self.external_provider = Some(provider.into());
        self
    }

    /// Select an installed OpenCode agent profile.
    #[must_use]
    pub fn with_agent(mut self, agent: impl Into<String>) -> Self {
        self.agent = Some(agent.into());
        self
    }

    /// Select a new, resumed, or forked session.
    #[must_use]
    pub fn with_session(mut self, session: SessionAction) -> Self {
        self.session = session;
        self
    }

    /// Request a new OpenCode-managed Git worktree for a fresh session.
    #[must_use]
    pub fn with_worktree(mut self, enabled: bool) -> Self {
        self.worktree = enabled;
        self
    }

    /// Set the end-to-end execution deadline, bounded to 24 hours.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Set the per-stream byte cap, bounded to 32 MiB.
    #[must_use]
    pub fn with_max_output_bytes(mut self, bytes: usize) -> Self {
        self.max_output_bytes = bytes;
        self
    }

    /// Expose exactly the capabilities selected for this task.
    #[must_use]
    pub fn with_scope(mut self, scope: TaskScope) -> Self {
        self.scope = Some(scope);
        self
    }

    /// The task scope, or the adapter's empty default.
    #[must_use]
    pub fn scope(&self) -> TaskScope {
        self.scope.clone().unwrap_or_default()
    }
}

pub(super) fn validate_session(session: &SessionAction) -> Result<(), OpenCodeError> {
    let Some(value) = (match session {
        SessionAction::New => None,
        SessionAction::Resume(session) | SessionAction::Fork(session) => Some(session),
    }) else {
        return Ok(());
    };
    if valid_argument(value, 128)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
    {
        Ok(())
    } else {
        Err(OpenCodeError::InvalidSession)
    }
}

pub(super) fn valid_argument(value: &str, max_bytes: usize) -> bool {
    !value.trim().is_empty() && value.len() <= max_bytes && !value.chars().any(char::is_control)
}

pub(super) fn valid_agent(value: &str) -> bool {
    valid_argument(value, 128)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
}

pub(super) fn valid_provider(value: &str) -> bool {
    valid_argument(value, 64)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-.".contains(&byte))
}
