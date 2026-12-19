//! AXVORA agentic engineering harness.
//!
//! The harness is a small, dependency-light engine that persists requirements,
//! tasks, session state, blockers, and verification evidence under `.harness/`.
//! It is usable by a human or an agent and never requires an LLM.

#[cfg(feature = "acp")]
pub mod acp;
pub mod audit;
pub mod cli;
pub mod context;
pub mod contracts;
#[cfg(any(feature = "ollama", feature = "unsloth"))]
pub mod decision;
pub mod doctor;
mod endpoint;
pub mod error;
pub mod evaluate;
pub mod evidence;
pub mod gates;
pub mod graph;
pub mod handoff;
#[cfg(any(feature = "ollama", feature = "unsloth"))]
pub mod inference;
#[cfg(feature = "mcp")]
pub mod mcp;
#[cfg(feature = "mcp-http")]
pub mod mcp_http;
pub mod model;
mod model_id;
pub mod opencode;
pub mod plugin_policy;
pub mod plugin_stdio;
pub mod review;
pub mod sandbox;
pub mod store;
pub mod tasks;
pub mod worktree;

pub use error::{HarnessError, Result};
pub use store::Harness;
