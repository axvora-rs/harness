//! Runtime, model, and agent merge steps (configuration outranks discovery).

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use crate::{
    agents::{
        descriptor::{
            AgentDescriptor, HealthReason, InventorySource, ModelDescriptor, RuntimeHealth,
        },
        discovery::DiscoveryReport,
        ids::{AgentId, ModelAlias, ModelId, RuntimeId},
    },
    model::{AgentAdapterFile, HarnessConfigFile},
    opencode,
};

use super::{AgentEntry, AgentRegistry, ModelEntry, RuntimeEntry, descriptor_for};

impl AgentRegistry {
    pub(super) fn merge_runtimes(
        &mut self,
        config: &HarnessConfigFile,
        discovery: DiscoveryReport,
    ) {
        for inventory in discovery.runtimes {
            let configured = config.runtimes.get(inventory.id.as_str());
            let settings = configured.cloned().unwrap_or_default();
            self.validate_runtime_settings(&inventory.id, &settings);
            // Explicit configuration outranks a probed binary path.
            let binary = match configured {
                Some(settings) => {
                    opencode::resolve_executable(Path::new(&settings.binary), &self.root)
                        .unwrap_or_else(|| PathBuf::from(&settings.binary))
                }
                None => inventory.binary.clone(),
            };
            let descriptor = descriptor_for(&inventory.id, &inventory.kind, &settings);
            let models = inventory
                .models
                .iter()
                .map(|model| ModelDescriptor {
                    runtime: inventory.id.clone(),
                    model: model.clone(),
                    source: InventorySource::Discovered,
                })
                .collect();
            let agents = inventory
                .agents
                .iter()
                .map(|agent| AgentDescriptor {
                    id: agent.clone(),
                    runtime: Some(inventory.id.clone()),
                    model: None,
                    source: InventorySource::Discovered,
                    enabled: false,
                    capabilities: BTreeSet::new(),
                })
                .collect();
            self.runtimes.insert(
                inventory.id.clone(),
                RuntimeEntry {
                    id: inventory.id,
                    settings,
                    descriptor,
                    health: inventory.health,
                    version: inventory.version,
                    binary,
                    models,
                    agents,
                    models_observed: inventory.models_observed,
                    agents_observed: inventory.agents_observed,
                },
            );
        }
        for (name, settings) in &config.runtimes {
            let Ok(id) = RuntimeId::new(name.clone()) else {
                self.error(format!("runtime '{name}' is not a valid identifier"));
                continue;
            };
            if self.runtimes.contains_key(&id) {
                continue;
            }
            self.validate_runtime_settings(&id, settings);
            self.warn(format!("runtime '{id}' was configured but not probed"));
            self.runtimes.insert(
                id.clone(),
                RuntimeEntry {
                    id: id.clone(),
                    settings: settings.clone(),
                    descriptor: descriptor_for(&id, &settings.kind, settings),
                    health: RuntimeHealth::Unavailable {
                        reason: HealthReason::ProbeFailed,
                    },
                    version: None,
                    binary: PathBuf::from(&settings.binary),
                    models: Vec::new(),
                    agents: Vec::new(),
                    models_observed: false,
                    agents_observed: false,
                },
            );
        }
    }

    pub(super) fn merge_models(&mut self, config: &HarnessConfigFile) {
        for (alias, definition) in &config.models {
            let Ok(alias_id) = ModelAlias::new(alias.clone()) else {
                self.error(format!("model alias '{alias}' is not a valid identifier"));
                continue;
            };
            let model = match ModelId::new(definition.model.clone()) {
                Ok(model) => model,
                Err(error) => {
                    self.error(format!("model alias '{alias}' has an invalid id: {error}"));
                    continue;
                }
            };
            if !self.runtimes.values().any(|runtime| {
                runtime
                    .settings
                    .local_providers
                    .contains(&model.provider().to_owned())
            }) && !self.runtimes.values().any(|runtime| {
                runtime
                    .settings
                    .external_providers
                    .iter()
                    .any(|provider| provider == model.provider())
            }) {
                self.warn(format!(
                    "model alias '{alias}' uses provider '{}' that no runtime declares",
                    model.provider()
                ));
            }
            self.models.insert(
                alias_id.clone(),
                ModelEntry {
                    alias: alias_id,
                    model,
                    definition: definition.clone(),
                },
            );
        }
    }

    pub(super) fn merge_agents(&mut self, config: &HarnessConfigFile) {
        let discovered: Vec<AgentDescriptor> = self
            .runtimes
            .values()
            .flat_map(|runtime| runtime.agents.iter().cloned())
            .collect();
        for agent in discovered {
            if config.agents.contains_key(agent.id.as_str()) {
                continue;
            }
            if self.agents.contains_key(&agent.id) {
                self.warn(format!(
                    "agent profile '{}' was observed in more than one runtime; configure an explicit runtime",
                    agent.id
                ));
                continue;
            }
            self.agents.insert(
                agent.id.clone(),
                AgentEntry {
                    id: agent.id,
                    definition: AgentAdapterFile {
                        runtime: agent.runtime.map(|runtime| runtime.to_string()),
                        enabled: false,
                        ..AgentAdapterFile::default()
                    },
                    source: InventorySource::Discovered,
                },
            );
        }
        for (name, definition) in &config.agents {
            let Ok(id) = AgentId::new(name.clone()) else {
                self.error(format!("agent '{name}' is not a valid identifier"));
                continue;
            };
            if let Some(runtime) = &definition.runtime {
                match RuntimeId::new(runtime.clone()) {
                    Ok(runtime) if !self.runtimes.contains_key(&runtime) => {
                        self.error(format!(
                            "agent '{id}' references unknown runtime '{runtime}'"
                        ));
                    }
                    Ok(_) => {}
                    Err(error) => {
                        self.error(format!("agent '{id}' has an invalid runtime: {error}"))
                    }
                }
            }
            if let Some(model) = &definition.model {
                match ModelAlias::new(model.clone()) {
                    Ok(model) if !self.models.contains_key(&model) => {
                        self.error(format!(
                            "agent '{id}' references unknown model alias '{model}'"
                        ));
                    }
                    Ok(_) => {}
                    Err(error) => {
                        self.error(format!("agent '{id}' has an invalid model alias: {error}"))
                    }
                }
            }
            if let Some(profile) = &definition.profile
                && profile.trim().is_empty()
            {
                self.error(format!("agent '{id}' has an empty profile"));
            }
            self.agents.insert(
                id.clone(),
                AgentEntry {
                    id,
                    definition: definition.clone(),
                    source: InventorySource::Configured,
                },
            );
        }
    }
}
