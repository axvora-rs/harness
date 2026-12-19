//! Bounded, headless execution through the installed OpenCode CLI.
//!
//! The adapter always selects an explicit model and uses the CLI's JSON event
//! format. Provider routing, privacy, and pricing remain configuration-defined;
//! this module does not discover a free model or fall back to another provider.

use std::{
    ffi::{OsStr, OsString},
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde_json::Map;

use crate::{
    contracts::{Capability, CapabilityManifest},
    endpoint::is_loopback_http_endpoint,
    model_id::is_cloud_ollama_model,
};

mod events;
mod process;

use events::parse_events;
pub use events::{OpenCodeEvent, OpenCodeUsage};
#[cfg(all(unix, test))]
use process::unix_process_group_empty;
pub use process::{OpenCodeProcess, OpenCodeResult};
use process::{spawn_reader, terminate};

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const MAX_TIMEOUT: Duration = Duration::from_secs(24 * 60 * 60);
const DEFAULT_MAX_OUTPUT_BYTES: usize = 4 * 1024 * 1024;
const MAX_OUTPUT_BYTES: usize = 32 * 1024 * 1024;
const MAX_PROMPT_BYTES: usize = 1024 * 1024;
const MAX_AGENT_PROFILE_BYTES: u64 = 1024 * 1024;
static NEXT_CONFIG_DIRECTORY: AtomicU64 = AtomicU64::new(0);
const DEFAULT_BINARY: &str = "opencode";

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
}

/// Configuration for one explicit OpenCode model and project directory.
#[derive(Clone, Debug)]
pub struct OpenCodeConfig {
    binary: PathBuf,
    project_root: PathBuf,
    model: String,
    endpoint: String,
    data_policy: Option<OpenCodeDataPolicy>,
    agent: Option<String>,
    session: SessionAction,
    worktree: bool,
    timeout: Duration,
    max_output_bytes: usize,
}

impl Default for OpenCodeConfig {
    fn default() -> Self {
        Self {
            binary: PathBuf::from(DEFAULT_BINARY),
            project_root: PathBuf::from("."),
            model: String::new(),
            endpoint: "http://127.0.0.1:11434".to_owned(),
            data_policy: None,
            agent: None,
            session: SessionAction::New,
            worktree: false,
            timeout: DEFAULT_TIMEOUT,
            max_output_bytes: DEFAULT_MAX_OUTPUT_BYTES,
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
}

/// Availability as observed by the current executable lookup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenCodeAvailability {
    /// A matching executable file was found; launch may still fail.
    ExecutableFound,
    /// No executable matching the configured binary was found.
    ExecutableMissing,
}

/// Provider-independent capabilities exposed by this CLI adapter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenCodeCapability {
    ExplicitModel,
    AgentProfile,
    NewSession,
    ResumeSession,
    ForkSession,
    Worktree,
    Cancellation,
    Deadline,
    JsonEvents,
}

/// Privacy boundary reported by the adapter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenCodePrivacy {
    /// The adapter pins model requests to `http://127.0.0.1:11434/v1`.
    LocalOllamaLoopback,
    /// The adapter pins requests to a configured loopback endpoint.
    LocalLoopback,
}

/// Cost information reported by the adapter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenCodeCost {
    /// Inference runs on the local Ollama service; no external model price is claimed.
    LocalCompute,
}

/// Explicit capabilities and operational limits for a configured OpenCode run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenCodeBackendMetadata {
    pub model: String,
    pub agent: Option<String>,
    pub availability: OpenCodeAvailability,
    pub capabilities: Vec<OpenCodeCapability>,
    /// Provider-neutral, versioned capabilities for consumers that negotiate
    /// requirements without depending on this adapter's type names.
    pub capability_manifest: CapabilityManifest,
    pub timeout: Duration,
    pub max_prompt_bytes: usize,
    pub max_output_bytes_per_stream: usize,
    pub privacy: OpenCodePrivacy,
    pub cost: OpenCodeCost,
}

/// A configured OpenCode subprocess adapter.
#[derive(Clone, Debug)]
pub struct OpenCodeRunner {
    config: OpenCodeConfig,
}

impl OpenCodeRunner {
    /// Validate the model, project directory, session policy, and resource limits.
    pub fn new(mut config: OpenCodeConfig) -> Result<Self, OpenCodeError> {
        let provider_prefix = match config.data_policy {
            Some(OpenCodeDataPolicy::LocalOllama) => "ollama/",
            Some(OpenCodeDataPolicy::LocalUnsloth) => "unsloth/",
            None => return Err(OpenCodeError::InvalidConfig),
        };
        if config.data_policy == Some(OpenCodeDataPolicy::LocalOllama)
            && config
                .model
                .strip_prefix("ollama/")
                .is_some_and(is_cloud_ollama_model)
        {
            return Err(OpenCodeError::CloudModelNotAllowed);
        }
        if !valid_argument(&config.model, 256)
            || !config.model.starts_with(provider_prefix)
            || config.model.len() <= provider_prefix.len()
            || !is_loopback_http_endpoint(&config.endpoint)
            || config.timeout.is_zero()
            || config.timeout > MAX_TIMEOUT
            || config.max_output_bytes == 0
            || config.max_output_bytes > MAX_OUTPUT_BYTES
            || !config.agent.as_deref().is_none_or(valid_agent)
        {
            return Err(OpenCodeError::InvalidConfig);
        }
        validate_session(&config.session)?;
        if config.worktree && config.session != SessionAction::New {
            return Err(OpenCodeError::InvalidConfig);
        }
        config.project_root =
            fs::canonicalize(&config.project_root).map_err(OpenCodeError::ProjectRoot)?;
        if !config.project_root.is_dir() {
            return Err(OpenCodeError::InvalidConfig);
        }
        Ok(Self { config })
    }

    /// Return capabilities and current executable lookup without launching a model.
    pub fn metadata(&self) -> OpenCodeBackendMetadata {
        let capabilities = vec![
            OpenCodeCapability::ExplicitModel,
            OpenCodeCapability::AgentProfile,
            OpenCodeCapability::NewSession,
            OpenCodeCapability::ResumeSession,
            OpenCodeCapability::ForkSession,
            OpenCodeCapability::Worktree,
            OpenCodeCapability::Cancellation,
            OpenCodeCapability::Deadline,
            OpenCodeCapability::JsonEvents,
        ];
        let capability_manifest = CapabilityManifest::new(capabilities.iter().filter_map(
            |capability| match capability {
                OpenCodeCapability::ExplicitModel => Some(Capability::ExplicitModelSelection),
                OpenCodeCapability::AgentProfile => Some(Capability::AgentProfiles),
                OpenCodeCapability::NewSession => Some(Capability::SessionCreation),
                OpenCodeCapability::ResumeSession => Some(Capability::SessionRecovery),
                OpenCodeCapability::ForkSession => Some(Capability::SessionFork),
                OpenCodeCapability::Worktree => Some(Capability::IsolatedWorkspace),
                OpenCodeCapability::Cancellation => Some(Capability::Cancellation),
                OpenCodeCapability::Deadline => None,
                OpenCodeCapability::JsonEvents => Some(Capability::StructuredEvents),
            },
        ));
        OpenCodeBackendMetadata {
            model: self.config.model.clone(),
            agent: self.config.agent.clone(),
            availability: if executable_exists(&self.config.binary, &self.config.project_root) {
                OpenCodeAvailability::ExecutableFound
            } else {
                OpenCodeAvailability::ExecutableMissing
            },
            capabilities,
            capability_manifest,
            timeout: self.config.timeout,
            max_prompt_bytes: MAX_PROMPT_BYTES,
            max_output_bytes_per_stream: self.config.max_output_bytes,
            privacy: OpenCodePrivacy::LocalLoopback,
            cost: OpenCodeCost::LocalCompute,
        }
    }

    /// Start a supervised `opencode run --format json --standalone` process.
    ///
    /// Dropping the returned handle requests process-group termination and reaps
    /// the direct child. Call [`OpenCodeProcess::cancel`] to report a host refusal.
    pub fn spawn(&self, prompt: &str) -> Result<OpenCodeProcess, OpenCodeError> {
        if prompt.trim().is_empty() || prompt.len() > MAX_PROMPT_BYTES {
            return Err(OpenCodeError::InvalidPrompt);
        }
        let deadline = Instant::now()
            .checked_add(self.config.timeout)
            .ok_or(OpenCodeError::InvalidConfig)?;

        let mut command = Command::new(&self.config.binary);
        command
            .current_dir(&self.config.project_root)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let config_directory = configure_local_environment(&mut command, &self.config)?;
        configure_process_group(&mut command);
        command.args(command_arguments(&self.config, prompt));
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                let _ = fs::remove_dir_all(&config_directory);
                return Err(OpenCodeError::Spawn(error));
            }
        };
        let Some(stdout) = child.stdout.take() else {
            let _ = terminate(&mut child);
            let _ = fs::remove_dir_all(&config_directory);
            return Err(OpenCodeError::MissingPipe);
        };
        let Some(stderr) = child.stderr.take() else {
            let _ = terminate(&mut child);
            let _ = fs::remove_dir_all(&config_directory);
            return Err(OpenCodeError::MissingPipe);
        };
        let stdout_overflow = Arc::new(AtomicBool::new(false));
        let stderr_overflow = Arc::new(AtomicBool::new(false));
        let stdout_reader = match spawn_reader(
            stdout,
            self.config.max_output_bytes,
            Arc::clone(&stdout_overflow),
        ) {
            Ok(reader) => reader,
            Err(error) => {
                terminate(&mut child);
                let _ = fs::remove_dir_all(&config_directory);
                return Err(OpenCodeError::ReaderSpawn(error));
            }
        };
        let stderr_reader = match spawn_reader(
            stderr,
            self.config.max_output_bytes,
            Arc::clone(&stderr_overflow),
        ) {
            Ok(reader) => reader,
            Err(error) => {
                terminate(&mut child);
                drop(stdout_reader);
                let _ = fs::remove_dir_all(&config_directory);
                return Err(OpenCodeError::ReaderSpawn(error));
            }
        };

        Ok(OpenCodeProcess {
            child,
            stdout_reader: Some(stdout_reader),
            stderr_reader: Some(stderr_reader),
            stdout_overflow,
            stderr_overflow,
            deadline,
            max_output_bytes: self.config.max_output_bytes,
            completed: false,
            config_directory: Some(config_directory),
        })
    }
}

/// Typed failures from process setup, resource limits, and event validation.
#[derive(Debug)]
pub enum OpenCodeError {
    CloudModelNotAllowed,
    InvalidConfig,
    InvalidSession,
    InvalidPrompt,
    ProjectRoot(io::Error),
    StateDirectory(io::Error),
    SystemConfiguration,
    SystemConfigurationCheck(io::Error),
    UnsupportedPlatform,
    AgentProfile(io::Error),
    InvalidAgentProfile,
    AgentProfileTooLarge,
    InvalidStateDirectory,
    Spawn(io::Error),
    ReaderSpawn(io::Error),
    Reader(io::Error),
    ReaderPanicked,
    Wait(io::Error),
    MissingPipe,
    TimedOut,
    ProcessTreeCleanup,
    OutputTooLarge { limit: usize },
    InvalidJsonEvent,
    TooManyEvents,
    AlreadyCompleted,
}

impl std::fmt::Display for OpenCodeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::CloudModelNotAllowed => {
                formatter.write_str("Ollama Cloud models are not allowed by local-only policy")
            }
            Self::InvalidConfig => formatter.write_str("invalid OpenCode runner configuration"),
            Self::InvalidSession => formatter.write_str("invalid OpenCode session identifier"),
            Self::InvalidPrompt => formatter.write_str("prompt is empty or exceeds its byte limit"),
            Self::ProjectRoot(_) => formatter.write_str("OpenCode project root is unavailable"),
            Self::StateDirectory(_) => {
                formatter.write_str("OpenCode state directory is unavailable")
            }
            Self::SystemConfiguration => formatter
                .write_str("system-managed OpenCode configuration prevents local-only execution"),
            Self::SystemConfigurationCheck(_) => {
                formatter.write_str("could not verify system-managed OpenCode configuration")
            }
            Self::UnsupportedPlatform => {
                formatter.write_str("local-only OpenCode execution is unsupported on this platform")
            }
            Self::AgentProfile(_) => formatter.write_str("OpenCode agent profile is unavailable"),
            Self::InvalidAgentProfile => {
                formatter.write_str("OpenCode agent profile escapes the project root")
            }
            Self::AgentProfileTooLarge => {
                formatter.write_str("OpenCode agent profile exceeds its byte limit")
            }
            Self::InvalidStateDirectory => {
                formatter.write_str("OpenCode state directory escapes the project root")
            }
            Self::Spawn(_) => formatter.write_str("could not start the OpenCode CLI"),
            Self::ReaderSpawn(_) => formatter.write_str("could not supervise OpenCode output"),
            Self::Reader(_) => formatter.write_str("could not read OpenCode output"),
            Self::ReaderPanicked => formatter.write_str("OpenCode output reader panicked"),
            Self::Wait(_) => formatter.write_str("could not supervise the OpenCode process"),
            Self::MissingPipe => formatter.write_str("OpenCode output pipe was not created"),
            Self::TimedOut => formatter.write_str("OpenCode execution exceeded its deadline"),
            Self::ProcessTreeCleanup => {
                formatter.write_str("could not confirm OpenCode process-tree cleanup")
            }
            Self::OutputTooLarge { limit } => {
                write!(formatter, "OpenCode output exceeded the {limit}-byte limit")
            }
            Self::InvalidJsonEvent => formatter.write_str("OpenCode emitted an invalid JSON event"),
            Self::TooManyEvents => formatter.write_str("OpenCode emitted too many JSON events"),
            Self::AlreadyCompleted => formatter.write_str("OpenCode process already completed"),
        }
    }
}

impl std::error::Error for OpenCodeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::ProjectRoot(error)
            | Self::StateDirectory(error)
            | Self::SystemConfigurationCheck(error)
            | Self::AgentProfile(error)
            | Self::Spawn(error)
            | Self::ReaderSpawn(error)
            | Self::Reader(error)
            | Self::Wait(error) => Some(error),
            _ => None,
        }
    }
}

fn command_arguments(config: &OpenCodeConfig, prompt: &str) -> Vec<OsString> {
    let mut args = vec![
        "run",
        "--model",
        &config.model,
        "--format",
        "json",
        "--standalone",
    ]
    .into_iter()
    .map(OsString::from)
    .collect::<Vec<_>>();
    if let Some(agent) = &config.agent {
        args.push("--agent".into());
        args.push(agent.into());
    }
    match &config.session {
        SessionAction::New => {}
        SessionAction::Resume(session) => {
            args.push("--session".into());
            args.push(session.into());
        }
        SessionAction::Fork(session) => {
            args.push("--session".into());
            args.push(session.into());
            args.push("--fork".into());
        }
    }
    if config.worktree {
        args.push("--worktree".into());
    }
    args.push("--".into());
    args.push(prompt.into());
    args
}

fn configure_process_group(command: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
}

fn configure_local_environment(
    command: &mut Command,
    config: &OpenCodeConfig,
) -> Result<PathBuf, OpenCodeError> {
    ensure_no_system_configuration()?;
    let harness_root = config.project_root.join(".harness");
    ensure_real_directory(&harness_root)?;
    let state_root_path = harness_root.join("opencode");
    ensure_real_directory(&state_root_path)?;
    let state_root = fs::canonicalize(state_root_path).map_err(OpenCodeError::StateDirectory)?;
    if !state_root.starts_with(&config.project_root) {
        return Err(OpenCodeError::InvalidStateDirectory);
    }
    restrict_state_directory_permissions(&state_root)?;

    let home = state_root.join("home");
    let config_home = state_root.join("config");
    let data_home = state_root.join("data");
    let cache_home = state_root.join("cache");
    let state_home = state_root.join("state");
    for path in [&home, &config_home, &data_home, &cache_home, &state_home] {
        ensure_real_directory(path)?;
        let resolved_path = fs::canonicalize(path).map_err(OpenCodeError::StateDirectory)?;
        if !resolved_path.starts_with(&state_root) {
            return Err(OpenCodeError::InvalidStateDirectory);
        }
        restrict_state_directory_permissions(&resolved_path)?;
    }

    let config_directory = create_run_config_directory(&state_root, config)?;

    let (provider_id, provider_name, provider_prefix) = match config.data_policy {
        Some(OpenCodeDataPolicy::LocalOllama) => ("ollama", "Ollama", "ollama/"),
        Some(OpenCodeDataPolicy::LocalUnsloth) => ("unsloth", "Unsloth", "unsloth/"),
        None => return Err(OpenCodeError::InvalidConfig),
    };
    let model_id = config
        .model
        .strip_prefix(provider_prefix)
        .ok_or(OpenCodeError::InvalidConfig)?;
    let mut models = Map::new();
    models.insert(model_id.to_owned(), serde_json::json!({"name": model_id}));
    let mut agents = Map::new();
    if let Some(agent) = &config.agent {
        agents.insert(
            agent.clone(),
            serde_json::json!({"model": {"providerID": provider_id, "model": model_id}}),
        );
    }
    let provider_config = serde_json::json!({
        "$schema": "https://opencode.ai/config.json",
        "model": config.model,
        "providers": {
            (provider_id): {
                "name": provider_name,
                "package": "@opencode/ai/providers/openai-compatible",
                "settings": {"baseURL": format!("{}/v1", config.endpoint.trim_end_matches('/'))},
                "models": models
            }
        },
        "agents": agents,
        "mcp": {"servers": {}},
        "plugins": []
    });
    let provider_config = match serde_json::to_string(&provider_config) {
        Ok(config) => config,
        Err(_) => {
            let _ = fs::remove_dir_all(&config_directory);
            return Err(OpenCodeError::InvalidConfig);
        }
    };

    command.env_clear();
    for name in ["PATH", "TMPDIR", "TMP", "TEMP", "LANG", "LC_ALL", "TERM"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    #[cfg(windows)]
    for name in ["SYSTEMROOT", "WINDIR"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", &config_home)
        .env("XDG_DATA_HOME", &data_home)
        .env("XDG_CACHE_HOME", &cache_home)
        .env("XDG_STATE_HOME", &state_home)
        .env("APPDATA", config_home.join("appdata"))
        .env("LOCALAPPDATA", data_home.join("local"))
        .env("USERPROFILE", &home)
        .env("OPENCODE_CONFIG_CONTENT", provider_config)
        .env("OPENCODE_CONFIG_DIR", &config_directory)
        .env("OPENCODE_CONFIG_PROJECT_DISABLE", "1")
        .env("OPENCODE_DISABLE_CLAUDE_CODE", "1")
        .env("OPENCODE_DISABLE_CLAUDE_CODE_SKILLS", "1");
    Ok(config_directory)
}

fn ensure_real_directory(path: &Path) -> Result<(), OpenCodeError> {
    loop {
        match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                return Err(OpenCodeError::InvalidStateDirectory);
            }
            Ok(_) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => match fs::create_dir(path) {
                Ok(()) => return Ok(()),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(OpenCodeError::StateDirectory(error)),
            },
            Err(error) => return Err(OpenCodeError::StateDirectory(error)),
        }
    }
}

#[cfg(unix)]
fn restrict_state_directory_permissions(path: &Path) -> Result<(), OpenCodeError> {
    use std::os::unix::fs::PermissionsExt;

    let mut permissions = fs::metadata(path)
        .map_err(OpenCodeError::StateDirectory)?
        .permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(path, permissions).map_err(OpenCodeError::StateDirectory)
}

#[cfg(not(unix))]
fn restrict_state_directory_permissions(_path: &Path) -> Result<(), OpenCodeError> {
    Ok(())
}

fn ensure_no_system_configuration() -> Result<(), OpenCodeError> {
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        return Err(OpenCodeError::UnsupportedPlatform);
    }

    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    {
        #[cfg(target_os = "macos")]
        let system_directory = PathBuf::from("/Library/Application Support/opencode");
        #[cfg(target_os = "linux")]
        let system_directory = PathBuf::from("/etc/opencode");
        #[cfg(windows)]
        let system_directory = PathBuf::from(r"C:\ProgramData\opencode");

        if system_directory_has_configuration(&system_directory)? {
            return Err(OpenCodeError::SystemConfiguration);
        }

        #[cfg(target_os = "macos")]
        {
            let managed_preferences = PathBuf::from("/Library/Managed Preferences");
            if path_is_present_fail_closed(&managed_preferences.join("ai.opencode.managed.plist"))?
            {
                return Err(OpenCodeError::SystemConfiguration);
            }
            let username = current_username().map_err(OpenCodeError::SystemConfigurationCheck)?;
            let user_managed_config = managed_preferences
                .join(username)
                .join("ai.opencode.managed.plist");
            if path_is_present_fail_closed(&user_managed_config)? {
                return Err(OpenCodeError::SystemConfiguration);
            }
        }
        Ok(())
    }
}

#[cfg(any(target_os = "macos", all(test, unix)))]
fn path_is_present_fail_closed(path: &Path) -> Result<bool, OpenCodeError> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(OpenCodeError::StateDirectory(error)),
    }
}

fn system_directory_has_configuration(path: &Path) -> Result<bool, OpenCodeError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(OpenCodeError::StateDirectory(error)),
    };
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Ok(true);
    }

    let mut entries = fs::read_dir(path).map_err(OpenCodeError::StateDirectory)?;
    Ok(entries
        .next()
        .transpose()
        .map_err(OpenCodeError::StateDirectory)?
        .is_some())
}

#[cfg(target_os = "macos")]
fn current_username() -> io::Result<OsString> {
    use std::path::Component;

    let output = Command::new("/usr/bin/id").arg("-un").output()?;
    if !output.status.success() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "could not resolve the current macOS user",
        ));
    }
    let username = String::from_utf8(output.stdout)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let username = username.trim();
    let mut components = Path::new(username).components();
    if !matches!(components.next(), Some(Component::Normal(_))) || components.next().is_some() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the resolved macOS username is not a single path component",
        ));
    }
    Ok(OsString::from(username))
}

fn create_run_config_directory(
    state_root: &Path,
    config: &OpenCodeConfig,
) -> Result<PathBuf, OpenCodeError> {
    let run_id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| OpenCodeError::InvalidConfig)?
        .as_nanos();
    let counter = NEXT_CONFIG_DIRECTORY.fetch_add(1, Ordering::Relaxed);
    let directory = state_root.join(format!(
        "run-config-{}-{run_id}-{counter}",
        std::process::id()
    ));
    fs::create_dir(&directory).map_err(OpenCodeError::StateDirectory)?;
    if !fs::canonicalize(&directory)
        .map_err(OpenCodeError::StateDirectory)?
        .starts_with(state_root)
    {
        let _ = fs::remove_dir_all(&directory);
        return Err(OpenCodeError::InvalidStateDirectory);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(&directory)
            .map_err(OpenCodeError::StateDirectory)?
            .permissions();
        permissions.set_mode(0o700);
        fs::set_permissions(&directory, permissions).map_err(OpenCodeError::StateDirectory)?;
    }

    let result = (|| {
        let agents_directory = directory.join("agents");
        fs::create_dir(&agents_directory).map_err(OpenCodeError::StateDirectory)?;
        if let Some(agent) = &config.agent {
            let source = config
                .project_root
                .join(".opencode")
                .join("agents")
                .join(format!("{agent}.md"));
            if source.exists() {
                let source = fs::canonicalize(source).map_err(OpenCodeError::AgentProfile)?;
                if !source.starts_with(&config.project_root) {
                    return Err(OpenCodeError::InvalidAgentProfile);
                }
                let metadata = fs::metadata(&source).map_err(OpenCodeError::AgentProfile)?;
                if metadata.len() > MAX_AGENT_PROFILE_BYTES {
                    return Err(OpenCodeError::AgentProfileTooLarge);
                }
                let destination = agents_directory.join(format!("{agent}.md"));
                let mut profile = Vec::new();
                fs::File::open(source)
                    .map_err(OpenCodeError::AgentProfile)?
                    .take(MAX_AGENT_PROFILE_BYTES + 1)
                    .read_to_end(&mut profile)
                    .map_err(OpenCodeError::AgentProfile)?;
                if profile.len() as u64 > MAX_AGENT_PROFILE_BYTES {
                    return Err(OpenCodeError::AgentProfileTooLarge);
                }
                fs::write(destination, profile).map_err(OpenCodeError::AgentProfile)?;
            }
        }
        Ok(())
    })();
    if let Err(error) = result {
        let _ = fs::remove_dir_all(&directory);
        return Err(error);
    }
    Ok(directory)
}

fn validate_session(session: &SessionAction) -> Result<(), OpenCodeError> {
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

fn valid_argument(value: &str, max_bytes: usize) -> bool {
    !value.trim().is_empty() && value.len() <= max_bytes && !value.chars().any(char::is_control)
}

fn valid_agent(value: &str) -> bool {
    valid_argument(value, 128)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
}

fn executable_exists(binary: &Path, project_root: &Path) -> bool {
    if binary.components().count() > 1 || binary.is_absolute() {
        let path = if binary.is_absolute() {
            binary.to_path_buf()
        } else {
            project_root.join(binary)
        };
        return executable_file_exists(&path);
    }
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path)
        .any(|directory| executable_candidate(&directory, binary.as_os_str()))
}

fn executable_candidate(directory: &Path, binary: &OsStr) -> bool {
    #[cfg(windows)]
    {
        let extensions =
            std::env::var_os("PATHEXT").unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".into());
        std::env::split_paths(&extensions).any(|extension| {
            let mut name = binary.to_os_string();
            name.push(extension);
            executable_file_exists(&directory.join(name))
        }) || executable_file_exists(&directory.join(binary))
    }
    #[cfg(not(windows))]
    {
        let path = directory.join(binary);
        executable_file_exists(&path)
    }
}

fn executable_file_exists(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        fs::metadata(path)
            .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

#[cfg(test)]
#[path = "opencode_tests.rs"]
mod tests;
