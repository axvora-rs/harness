//! Deployment topology validation for AXVORA applications.
//!
//! The same business logic must run as a modular monolith, independent
//! services, or a hybrid. A topology document makes those boundaries explicit
//! so validation can catch layering violations, hidden network boundaries,
//! duplicated data ownership, and provider leakage instead of discovering them
//! in production.

mod validate;

pub use validate::{TopologyIssue, TopologyReport, check};

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{HarnessError, Result};
use crate::model::SCHEMA;

/// Harness document holding the application topology.
pub const TOPOLOGY_FILE: &str = "topology.toml";

fn default_schema() -> u32 {
    SCHEMA
}

fn default_service() -> String {
    "app".to_owned()
}

/// Supported deployment shapes.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DeploymentTopology {
    #[default]
    ModularMonolith,
    IndependentServices,
    Hybrid,
}

impl DeploymentTopology {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ModularMonolith => "modular_monolith",
            Self::IndependentServices => "independent_services",
            Self::Hybrid => "hybrid",
        }
    }
}

/// Layer a module belongs to. Dependencies may only point inward or sideways
/// within the allowed matrix (see the validator).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum ModuleLayer {
    Domain,
    #[default]
    Application,
    Infrastructure,
    Adapter,
}

impl ModuleLayer {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Domain => "domain",
            Self::Application => "application",
            Self::Infrastructure => "infrastructure",
            Self::Adapter => "adapter",
        }
    }
}

/// Transport used by a module contract.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Transport {
    #[default]
    InProcess,
    Http,
    Grpc,
    Message,
}

impl Transport {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InProcess => "in_process",
            Self::Http => "http",
            Self::Grpc => "grpc",
            Self::Message => "message",
        }
    }

    pub fn is_remote(self) -> bool {
        !matches!(self, Self::InProcess)
    }
}

/// Deployment mode of one service inside the topology.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ServiceDeployment {
    #[default]
    Modular,
    Independent,
    Hybrid,
}

/// One bounded module.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct TopologyModule {
    pub id: String,
    #[serde(default)]
    pub layer: ModuleLayer,
    #[serde(default = "default_service")]
    pub service: String,
    /// Business entities whose data this module owns.
    #[serde(default)]
    pub owns: Vec<String>,
    #[serde(default)]
    pub depends_on: Vec<String>,
}

/// Explicit cross-module contract (port) with its transport.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct TopologyContract {
    pub id: String,
    pub owner: String,
    #[serde(default)]
    pub consumers: Vec<String>,
    #[serde(default)]
    pub transport: Transport,
}

/// Outbound adapter implementing a declared contract with a provider.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct TopologyAdapter {
    pub id: String,
    pub module: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub implements: Vec<String>,
}

/// One deployable service.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct TopologyService {
    pub id: String,
    #[serde(default)]
    pub deployment: ServiceDeployment,
}

/// Serialized topology document.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct TopologyFile {
    #[serde(default = "default_schema")]
    pub schema: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub deployment: DeploymentTopology,
    #[serde(default)]
    pub modules: Vec<TopologyModule>,
    #[serde(default)]
    pub contracts: Vec<TopologyContract>,
    #[serde(default)]
    pub adapters: Vec<TopologyAdapter>,
    #[serde(default)]
    pub services: Vec<TopologyService>,
}

impl Default for TopologyFile {
    fn default() -> Self {
        Self {
            schema: SCHEMA,
            name: String::new(),
            deployment: DeploymentTopology::default(),
            modules: Vec::new(),
            contracts: Vec::new(),
            adapters: Vec::new(),
            services: Vec::new(),
        }
    }
}

impl TopologyFile {
    /// Load a topology document from `path`.
    pub fn load(path: &Path) -> Result<Self> {
        let text = fs::read_to_string(path).map_err(|error| {
            HarnessError::Config(format!("cannot read {}: {error}", path.display()))
        })?;
        toml::from_str(&text).map_err(|error| {
            HarnessError::Config(format!("cannot parse {}: {error}", path.display()))
        })
    }

    /// Load the default `.harness/topology.toml`, returning `None` when absent.
    pub fn load_from_root(root: &Path) -> Result<Option<Self>> {
        let path = root.join(".harness").join(TOPOLOGY_FILE);
        if !path.is_file() {
            return Ok(None);
        }
        Self::load(&path).map(Some)
    }

    /// Modules indexed by id (first occurrence wins; validation reports duplicates).
    pub fn module_index(&self) -> BTreeMap<&str, &TopologyModule> {
        let mut index = BTreeMap::new();
        for module in &self.modules {
            index.entry(module.id.as_str()).or_insert(module);
        }
        index
    }
}
