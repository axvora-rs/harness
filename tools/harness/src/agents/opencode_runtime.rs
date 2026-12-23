//! OpenCode adapter for the provider-neutral agent runtime contract.
//!
//! This wraps the existing bounded `OpenCodeRunner`; it does not implement a
//! second process pipeline. Provider locality and external authorization come
//! from trusted runtime configuration, never from model output.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use crate::{
    model::RuntimeSettings,
    opencode::{
        self, OpenCodeConfig, OpenCodeDataPolicy, OpenCodeError, OpenCodeProcess, OpenCodeResult,
        OpenCodeRunner, SessionAction, TaskScope,
    },
};

use super::{
    descriptor::{DataClassification, DiscoverySupport, RuntimeDescriptor, RuntimeHealth},
    discovery,
    ids::{AgentId, ModelId, RuntimeId},
    runtime::{
        AgentRuntime, ExecutionOutcome, ExecutionPlan, ExecutionRequest, RunningExecution,
        RuntimeError, SessionRequest, Usage, WorkspaceIsolation,
    },
};

/// Configured OpenCode runtime.
#[derive(Clone)]
pub struct OpenCodeRuntime {
    id: RuntimeId,
    binary: PathBuf,
    project_root: PathBuf,
    endpoint: String,
    local_providers: BTreeSet<String>,
    external_providers: BTreeSet<String>,
    health: RuntimeHealth,
    discovery: DiscoverySupport,
}

impl OpenCodeRuntime {
    pub fn from_settings(
        id: RuntimeId,
        settings: &RuntimeSettings,
        project_root: &Path,
        health: RuntimeHealth,
        binary: PathBuf,
    ) -> Self {
        Self {
            id,
            binary,
            project_root: project_root.to_path_buf(),
            endpoint: settings.endpoint.clone(),
            local_providers: settings.local_providers.iter().cloned().collect(),
            external_providers: settings.external_providers.iter().cloned().collect(),
            health,
            discovery: DiscoverySupport {
                runtimes: true,
                agents: settings.discover_agents,
                models: settings.discover_models,
            },
        }
    }

    fn runner(&self, request: &ExecutionRequest) -> Result<OpenCodeRunner, RuntimeError> {
        if request.runtime != self.id {
            return Err(RuntimeError::InvalidRequest(
                "request runtime does not match adapter".to_owned(),
            ));
        }
        if let Some(reason) = self.health.unavailable_reason() {
            return Err(RuntimeError::HealthUnavailable(reason));
        }
        let provider = request.model.provider().to_owned();
        let (policy, external_provider) = if self.local_providers.contains(&provider) {
            let policy = match provider.as_str() {
                "ollama" => OpenCodeDataPolicy::LocalOllama,
                "unsloth" => OpenCodeDataPolicy::LocalUnsloth,
                _ => return Err(RuntimeError::UnsupportedProvider(provider)),
            };
            (Some(policy), None)
        } else if self.external_providers.contains(&provider) {
            if !request.data_classification.external_eligible() {
                return Err(RuntimeError::DataClassificationDenied {
                    classification: request.data_classification,
                    maximum: DataClassification::Internal,
                });
            }
            (None, Some(provider.clone()))
        } else {
            return Err(RuntimeError::UnauthorizedProvider(provider));
        };

        let profile = request
            .profile
            .clone()
            .unwrap_or_else(|| request.agent.as_str().to_owned());
        let mut config = OpenCodeConfig::default()
            .with_binary(&self.binary)
            .with_project_root(&request.project_root)
            .with_model(request.model.as_str())
            .with_endpoint(&self.endpoint)
            .with_agent(profile)
            .with_session(map_session(&request.session))
            .with_worktree(request.worktree)
            .with_timeout(request.timeout)
            .with_max_output_bytes(request.max_output_bytes);
        if let Some(policy) = policy {
            config = config.with_data_policy(policy);
        }
        let config = match external_provider {
            Some(provider) => config.with_external_provider(provider),
            None => config,
        };
        // Every runtime execution is task-scoped: capabilities not selected
        // for this task are denied even when a global configuration exists.
        let config = match request.scope.clone() {
            Some(scope) => config.with_scope(scope),
            None => config.with_scope(TaskScope::new()),
        };
        OpenCodeRunner::new(config)
            .map_err(|error| RuntimeError::adapter("opencode configuration", error))
    }
}

fn map_session(session: &SessionRequest) -> SessionAction {
    match session {
        SessionRequest::New => SessionAction::New,
        SessionRequest::Resume(id) => SessionAction::Resume(id.clone()),
        SessionRequest::Fork(id) => SessionAction::Fork(id.clone()),
    }
}

impl AgentRuntime for OpenCodeRuntime {
    fn descriptor(&self) -> RuntimeDescriptor {
        RuntimeDescriptor {
            id: self.id.clone(),
            kind: "opencode".to_owned(),
            capabilities: opencode::declared_capabilities(),
            discovery: self.discovery,
        }
    }

    fn health(&self) -> RuntimeHealth {
        self.health.clone()
    }

    fn discover_models(&self) -> Result<Vec<ModelId>, RuntimeError> {
        discovery::probe_models(&self.binary, &self.project_root)
            .map_err(|()| RuntimeError::DiscoveryFailed("models"))
    }

    fn discover_agents(&self) -> Result<Vec<AgentId>, RuntimeError> {
        discovery::probe_agents(&self.project_root)
            .map_err(|_| RuntimeError::DiscoveryFailed("agents"))
    }

    fn plan(&self, request: &ExecutionRequest) -> Result<ExecutionPlan, RuntimeError> {
        let runner = self.runner(request)?;
        Ok(ExecutionPlan {
            runtime: self.id.clone(),
            agent: request.agent.clone(),
            model: request.model.clone(),
            provider: request.model.provider().to_owned(),
            external: !self.local_providers.contains(request.model.provider()),
            isolation: if request.worktree || request.isolated_workspace {
                WorkspaceIsolation::GitWorktree
            } else {
                WorkspaceIsolation::Shared
            },
            timeout: request.timeout,
            max_output_bytes: request.max_output_bytes,
            arguments: runner.arguments("<prompt>"),
        })
    }

    fn launch(&self, request: ExecutionRequest) -> Result<Box<dyn RunningExecution>, RuntimeError> {
        let runner = self.runner(&request)?;
        let process = runner.spawn(&request.prompt).map_err(map_opencode_error)?;
        Ok(Box::new(OpenCodeExecution { process }))
    }
}

struct OpenCodeExecution {
    process: OpenCodeProcess,
}

impl RunningExecution for OpenCodeExecution {
    fn try_wait(&mut self) -> Result<Option<ExecutionOutcome>, RuntimeError> {
        self.process
            .try_wait()
            .map(|result| result.map(outcome))
            .map_err(map_opencode_error)
    }

    fn wait(&mut self) -> Result<ExecutionOutcome, RuntimeError> {
        self.process.wait().map(outcome).map_err(map_opencode_error)
    }

    fn cancel(&mut self) -> Result<(), RuntimeError> {
        self.process.cancel().map_err(map_opencode_error)
    }
}

fn outcome(result: OpenCodeResult) -> ExecutionOutcome {
    let usage = match result.usage {
        Some(usage) => Usage::Reported {
            input_tokens: usage.input_tokens,
            output_tokens: usage.output_tokens,
            cost: usage.cost,
        },
        None => Usage::Unknown,
    };
    ExecutionOutcome {
        success: result.success,
        exit_code: result.exit_code,
        session_id: result.session_id,
        text: result.text,
        usage,
        event_count: result.events.len(),
    }
}

fn map_opencode_error(error: OpenCodeError) -> RuntimeError {
    match error {
        OpenCodeError::TimedOut => RuntimeError::TimedOut,
        OpenCodeError::ProcessTreeCleanup => RuntimeError::CleanupFailed,
        other => RuntimeError::adapter("opencode execution", other),
    }
}
