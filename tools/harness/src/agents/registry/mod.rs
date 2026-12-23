//! Merge discovered inventory with trusted configuration.
//!
//! Precedence, lowest to highest: adapter defaults, discovered inventory,
//! `[runtimes]`, `[models]`, `[agents]`, and finally explicit CLI flags in the
//! executor. Only configured agents and model aliases are eligible for routing;
//! discovered entries remain inventory.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use serde::Serialize;

use crate::{
    contracts::CapabilityManifest,
    model::{
        AgentAdapterFile, HarnessConfigFile, ModelDefinition, RoutingConfig, WorkflowDefinition,
    },
    opencode,
};

use super::{
    descriptor::{
        AgentDescriptor, DiscoverySupport, InventorySource, ModelDescriptor, RuntimeDescriptor,
        RuntimeHealth,
    },
    discovery::DiscoveryReport,
    ids::{AgentId, ModelAlias, ModelId, RuntimeId},
    opencode_runtime::OpenCodeRuntime,
    runtime::{AgentRuntime, RuntimeError},
};

/// Severity of a registry validation finding.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueSeverity {
    Warning,
    Error,
}

/// One non-fatal configuration finding. Messages carry identifiers only.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct RegistryIssue {
    pub severity: IssueSeverity,
    pub message: String,
}

/// Locality of a provider according to trusted runtime policy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProviderAccess {
    Local,
    External,
    Unauthorized,
}

/// One runtime with its merged settings and observed inventory.
#[derive(Clone, Debug)]
pub struct RuntimeEntry {
    pub id: RuntimeId,
    pub settings: crate::model::RuntimeSettings,
    pub descriptor: RuntimeDescriptor,
    pub health: RuntimeHealth,
    pub version: Option<String>,
    pub binary: PathBuf,
    pub models: Vec<ModelDescriptor>,
    pub agents: Vec<AgentDescriptor>,
    pub models_observed: bool,
    pub agents_observed: bool,
}

/// One agent, configured or discovered.
#[derive(Clone, Debug)]
pub struct AgentEntry {
    pub id: AgentId,
    pub definition: AgentAdapterFile,
    pub source: InventorySource,
}

/// One trusted model alias.
#[derive(Clone, Debug)]
pub struct ModelEntry {
    pub alias: ModelAlias,
    pub model: ModelId,
    pub definition: ModelDefinition,
}

/// Merged runtime/agent/model inventory plus routing and workflow policy.
pub struct AgentRegistry {
    pub(crate) root: PathBuf,
    pub(crate) runtimes: BTreeMap<RuntimeId, RuntimeEntry>,
    pub(crate) agents: BTreeMap<AgentId, AgentEntry>,
    pub(crate) models: BTreeMap<ModelAlias, ModelEntry>,
    pub(crate) routing: RoutingConfig,
    pub(crate) workflows: BTreeMap<String, WorkflowDefinition>,
    pub(crate) issues: Vec<RegistryIssue>,
    pub(crate) discovery_warnings: Vec<String>,
}

impl AgentRegistry {
    /// Probe the project, then merge inventory with configuration.
    pub fn load(root: &Path, config: &HarnessConfigFile) -> Self {
        let discovery = super::discovery::discover(config, root);
        Self::from_parts(root, config.clone(), discovery)
    }

    /// Merge an already-collected discovery report. Used by tests and by
    /// callers that cache probes.
    pub fn from_parts(root: &Path, config: HarnessConfigFile, discovery: DiscoveryReport) -> Self {
        let mut registry = Self {
            root: root.to_path_buf(),
            runtimes: BTreeMap::new(),
            agents: BTreeMap::new(),
            models: BTreeMap::new(),
            routing: config.routing.clone(),
            workflows: config.workflows.clone(),
            issues: Vec::new(),
            discovery_warnings: discovery.warnings.clone(),
        };
        for warning in &discovery.warnings {
            registry.warn(warning.clone());
        }
        registry.merge_runtimes(&config, discovery);
        registry.merge_models(&config);
        registry.merge_agents(&config);
        registry.validate_routing();
        registry.validate_workflows();
        registry
    }
}

mod merge;
mod validate;

impl AgentRegistry {
    fn warn(&mut self, message: String) {
        self.issues.push(RegistryIssue {
            severity: IssueSeverity::Warning,
            message,
        });
    }

    fn error(&mut self, message: String) {
        self.issues.push(RegistryIssue {
            severity: IssueSeverity::Error,
            message,
        });
    }

    /// True when no validation error was recorded.
    pub fn is_valid(&self) -> bool {
        !self
            .issues
            .iter()
            .any(|issue| issue.severity == IssueSeverity::Error)
    }

    pub fn issues(&self) -> &[RegistryIssue] {
        &self.issues
    }

    pub fn discovery_warnings(&self) -> &[String] {
        &self.discovery_warnings
    }

    pub fn runtimes(&self) -> impl Iterator<Item = &RuntimeEntry> {
        self.runtimes.values()
    }

    pub fn agents(&self) -> impl Iterator<Item = &AgentEntry> {
        self.agents.values()
    }

    pub fn models(&self) -> impl Iterator<Item = &ModelEntry> {
        self.models.values()
    }

    pub fn runtime(&self, id: &RuntimeId) -> Option<&RuntimeEntry> {
        self.runtimes.get(id)
    }

    pub fn agent(&self, id: &AgentId) -> Option<&AgentEntry> {
        self.agents.get(id)
    }

    pub fn model(&self, alias: &ModelAlias) -> Option<&ModelEntry> {
        self.models.get(alias)
    }

    pub fn workflow(&self, name: &str) -> Option<&WorkflowDefinition> {
        self.workflows.get(name)
    }

    pub fn routing(&self) -> &RoutingConfig {
        &self.routing
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Locality of `provider` for `runtime`, from trusted configuration only.
    pub fn provider_access(&self, runtime: &RuntimeEntry, provider: &str) -> ProviderAccess {
        if runtime
            .settings
            .local_providers
            .iter()
            .any(|local| local == provider)
        {
            ProviderAccess::Local
        } else if runtime
            .settings
            .external_providers
            .iter()
            .any(|external| external == provider)
        {
            ProviderAccess::External
        } else {
            ProviderAccess::Unauthorized
        }
    }

    /// Construct the executable adapter for a runtime.
    pub fn adapter(&self, id: &RuntimeId) -> Result<Box<dyn AgentRuntime>, RuntimeError> {
        let entry = self
            .runtimes
            .get(id)
            .ok_or_else(|| RuntimeError::InvalidRequest(format!("unknown runtime '{id}'")))?;
        if entry.settings.kind != "opencode" {
            return Err(RuntimeError::UnsupportedRuntimeKind(
                entry.settings.kind.clone(),
            ));
        }
        Ok(Box::new(OpenCodeRuntime::from_settings(
            entry.id.clone(),
            &entry.settings,
            &self.root,
            entry.health.clone(),
            entry.binary.clone(),
        )))
    }

    /// Capability manifest for a runtime id, if known.
    pub fn capabilities(&self, id: &RuntimeId) -> Option<&CapabilityManifest> {
        self.runtimes
            .get(id)
            .map(|runtime| &runtime.descriptor.capabilities)
    }
}

fn descriptor_for(
    id: &RuntimeId,
    kind: &str,
    settings: &crate::model::RuntimeSettings,
) -> RuntimeDescriptor {
    RuntimeDescriptor {
        id: id.clone(),
        kind: kind.to_owned(),
        capabilities: if kind == "opencode" {
            opencode::declared_capabilities()
        } else {
            CapabilityManifest::new([])
        },
        discovery: DiscoverySupport {
            runtimes: kind == "opencode",
            agents: settings.discover_agents,
            models: settings.discover_models,
        },
    }
}
