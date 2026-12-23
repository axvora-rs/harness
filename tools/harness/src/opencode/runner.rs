//! Runner construction, backend metadata, CLI arguments, and supervised
//! spawning of the OpenCode process.

use std::ffi::OsString;
use std::fs;
use std::process::{Command, Stdio};
use std::sync::{Arc, atomic::AtomicBool};
use std::time::Instant;

use super::config::{
    OpenCodeConfig, OpenCodeDataPolicy, SessionAction, valid_agent, valid_argument, valid_provider,
    validate_session,
};
use super::discovery::resolve_executable;
use super::environment::{HostEnvironment, configure_environment};
use super::error::OpenCodeError;
use super::process::OpenCodeProcess;
use super::scope::ScopeExposure;
use super::state::remove_config_directory;
use super::{
    MAX_OUTPUT_BYTES, MAX_PROMPT_BYTES, MAX_TIMEOUT, OpenCodeAvailability, OpenCodeBackendMetadata,
    OpenCodeCapability, OpenCodeCost, OpenCodePrivacy,
};
use crate::contracts::{Capability, CapabilityManifest};
use crate::endpoint::is_loopback_http_endpoint;
use crate::model_id::is_cloud_ollama_model;
use crate::subprocess::{configure_process_group, spawn_reader, terminate};

/// A configured OpenCode subprocess adapter.
#[derive(Clone, Debug)]
pub struct OpenCodeRunner {
    config: OpenCodeConfig,
}

impl OpenCodeRunner {
    /// Validate the model, project directory, session policy, and resource limits.
    pub fn new(mut config: OpenCodeConfig) -> Result<Self, OpenCodeError> {
        let provider_prefix = match config.data_policy {
            Some(OpenCodeDataPolicy::LocalOllama) => {
                if config.external_provider.is_some() {
                    return Err(OpenCodeError::InvalidConfig);
                }
                "ollama/".to_owned()
            }
            Some(OpenCodeDataPolicy::LocalUnsloth) => {
                if config.external_provider.is_some() {
                    return Err(OpenCodeError::InvalidConfig);
                }
                "unsloth/".to_owned()
            }
            Some(OpenCodeDataPolicy::ExternalAuthorized) => {
                let provider = config
                    .external_provider
                    .as_deref()
                    .ok_or(OpenCodeError::InvalidConfig)?;
                if !valid_provider(provider) || provider == "ollama" || provider == "unsloth" {
                    return Err(OpenCodeError::InvalidConfig);
                }
                format!("{provider}/")
            }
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
        let endpoint_valid = match config.data_policy {
            Some(OpenCodeDataPolicy::LocalOllama | OpenCodeDataPolicy::LocalUnsloth) => {
                is_loopback_http_endpoint(&config.endpoint)
            }
            Some(OpenCodeDataPolicy::ExternalAuthorized) => true,
            None => false,
        };
        if !valid_argument(&config.model, 256)
            || !config.model.starts_with(&provider_prefix)
            || config.model.len() <= provider_prefix.len()
            || !endpoint_valid
            || config.timeout.is_zero()
            || config.timeout > MAX_TIMEOUT
            || config.max_output_bytes == 0
            || config.max_output_bytes > MAX_OUTPUT_BYTES
            || !config.agent.as_deref().is_none_or(valid_agent)
        {
            return Err(OpenCodeError::InvalidConfig);
        }
        validate_session(&config.session)?;
        if let Some(scope) = &config.scope {
            scope.validate()?;
        }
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
        let capability_manifest = declared_capabilities();
        let external = self.config.data_policy == Some(OpenCodeDataPolicy::ExternalAuthorized);
        OpenCodeBackendMetadata {
            model: self.config.model.clone(),
            agent: self.config.agent.clone(),
            availability: if resolve_executable(&self.config.binary, &self.config.project_root)
                .is_some()
            {
                OpenCodeAvailability::ExecutableFound
            } else {
                OpenCodeAvailability::ExecutableMissing
            },
            capabilities,
            capability_manifest,
            timeout: self.config.timeout,
            max_prompt_bytes: MAX_PROMPT_BYTES,
            max_output_bytes_per_stream: self.config.max_output_bytes,
            privacy: if external {
                OpenCodePrivacy::ExternalProvider
            } else {
                OpenCodePrivacy::LocalLoopback
            },
            cost: if external {
                OpenCodeCost::Unknown
            } else {
                OpenCodeCost::LocalCompute
            },
        }
    }

    /// Structured CLI arguments this runner would use for `prompt`.
    ///
    /// Intended for dry-run explanations; it never launches anything.
    pub fn arguments(&self, prompt: &str) -> Vec<String> {
        command_arguments(&self.config, prompt)
            .into_iter()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect()
    }

    /// What this run's generated configuration exposes.
    ///
    /// `runtime_verified` is false: this reports the generated document, not
    /// what a live OpenCode process actually loaded.
    pub fn exposure(&self) -> ScopeExposure {
        self.config.scope().exposure()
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
        let config_directory = Some(configure_environment(
            &mut command,
            &self.config,
            &HostEnvironment::capture(),
        )?);
        configure_process_group(&mut command);
        command.args(command_arguments(&self.config, prompt));
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                remove_config_directory(&config_directory);
                return Err(OpenCodeError::Spawn(error));
            }
        };
        let Some(stdout) = child.stdout.take() else {
            let _ = terminate(&mut child);
            remove_config_directory(&config_directory);
            return Err(OpenCodeError::MissingPipe);
        };
        let Some(stderr) = child.stderr.take() else {
            let _ = terminate(&mut child);
            remove_config_directory(&config_directory);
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
                remove_config_directory(&config_directory);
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
                remove_config_directory(&config_directory);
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
            config_directory,
        })
    }
}

/// Provider-neutral capabilities this adapter declares.
///
/// The manifest describes functionality only; it grants no permissions.
pub fn declared_capabilities() -> CapabilityManifest {
    CapabilityManifest::new([
        Capability::ExplicitModelSelection,
        Capability::AgentProfiles,
        Capability::SessionCreation,
        Capability::SessionRecovery,
        Capability::SessionFork,
        Capability::IsolatedWorkspace,
        Capability::Cancellation,
        Capability::StructuredEvents,
    ])
}

pub(super) fn command_arguments(config: &OpenCodeConfig, prompt: &str) -> Vec<OsString> {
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
