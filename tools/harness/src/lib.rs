//! AXVORA agentic engineering harness.
//!
//! The harness is a small, dependency-light engine that persists requirements,
//! tasks, session state, blockers, and verification evidence under `.harness/`.
//! It is usable by a human or an agent and never requires an LLM.

#[cfg(feature = "acp")]
pub mod acp;
pub mod agents;
pub mod audit;
pub mod capability;
pub mod cli;
pub mod collaboration;
pub mod context;
pub mod contracts;
#[cfg(any(feature = "ollama", feature = "unsloth"))]
pub mod decision;
pub mod doctor;
pub mod ecosystem;
mod endpoint;
pub mod error;
pub mod evaluate;
pub mod evidence;
pub mod gates;
pub mod goal;
pub mod graph;
pub mod handoff;
#[cfg(any(feature = "ollama", feature = "unsloth"))]
pub mod inference;
pub mod learning;
#[cfg(feature = "mcp")]
pub mod mcp;
#[cfg(feature = "mcp")]
mod mcp_access;
#[cfg(feature = "mcp")]
pub mod mcp_harness_goals;
#[cfg(feature = "mcp")]
pub mod mcp_harness_tasks;
#[cfg(feature = "mcp")]
pub mod mcp_harness_tools;
#[cfg(feature = "mcp-http")]
pub mod mcp_http;
#[cfg(feature = "mcp")]
pub mod mcp_server;
pub mod model;
mod model_id;
pub mod opencode;
pub mod plugin_hook;
pub mod plugin_package;
pub mod plugin_policy;
pub mod plugin_stdio;
pub mod recipe;
pub mod review;
pub mod routing;
pub mod sandbox;
pub mod spec;
pub mod store;
mod subprocess;
pub mod tasks;
mod token;
pub mod topology;
pub mod worktree;

pub use error::{HarnessError, Result};
pub use store::Harness;
