//! Bounded, headless execution through the installed OpenCode CLI.
//!
//! The adapter always selects an explicit model and uses the CLI's JSON event
//! format. Provider routing, privacy, and pricing remain configuration-defined;
//! this module does not discover a free model or fall back to another provider.
//!
//! Layout: the module root holds the backend metadata vocabulary and limits;
//! `config` holds run settings, `runner` the client, `environment` the isolated
//! execution context, `state` the owned run directories, `scope` the bounded
//! capability surface, `selection` its reuse of routing results, `evaluation`
//! the matched A/B/C/D descriptors, `discovery` executable lookup, and `error`
//! typed failures.

use std::time::Duration;

use crate::contracts::CapabilityManifest;

mod config;
mod discovery;
mod environment;
mod error;
mod evaluation;
mod events;
mod process;
mod runner;
mod scope;
mod selection;
mod state;

#[cfg(all(unix, test))]
use crate::subprocess::unix_process_group_empty;
pub use config::{OpenCodeConfig, OpenCodeDataPolicy, SessionAction};
pub use discovery::{executable_available, resolve_executable};
pub use error::OpenCodeError;
pub use evaluation::{ArmDescriptor, EvaluationArm, MatchedEvaluation};
use events::parse_events;
pub use events::{OpenCodeEvent, OpenCodeUsage};
pub use process::{OpenCodeProcess, OpenCodeResult};
pub use runner::{OpenCodeRunner, declared_capabilities};
pub use scope::{
    MAX_INSTRUCTIONS, MAX_MCP_SERVERS, MAX_NATIVE_TOOLS, MAX_PLUGINS, MAX_SKILLS, McpServerEntry,
    ProviderEntry, ScopeExposure, SkillExposure, TaskInstruction, TaskScope,
};
pub use selection::{ScopeSources, scope_from_route};

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const MAX_TIMEOUT: Duration = Duration::from_secs(24 * 60 * 60);
const DEFAULT_MAX_OUTPUT_BYTES: usize = 4 * 1024 * 1024;
const MAX_OUTPUT_BYTES: usize = 32 * 1024 * 1024;
const MAX_PROMPT_BYTES: usize = 1024 * 1024;
const MAX_AGENT_PROFILE_BYTES: u64 = 1024 * 1024;
static NEXT_CONFIG_DIRECTORY: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
const DEFAULT_BINARY: &str = "opencode";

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
    /// The caller explicitly authorized an external provider.
    ExternalProvider,
}

/// Cost information reported by the adapter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenCodeCost {
    /// Inference runs on the local Ollama service; no external model price is claimed.
    LocalCompute,
    /// Pricing is not known for this provider/model; it is not zero.
    Unknown,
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

#[cfg(test)]
#[path = "../opencode_effective_tests.rs"]
mod effective_tests;
#[cfg(test)]
#[path = "../opencode_routing_scope_tests.rs"]
mod routing_scope_tests;
#[cfg(test)]
#[path = "../opencode_scope_tests.rs"]
mod scope_tests;
#[cfg(test)]
#[path = "../opencode_tests.rs"]
mod tests;
