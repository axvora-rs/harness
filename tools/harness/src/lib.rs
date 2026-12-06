//! AXVORA agentic engineering harness.
//!
//! The harness is a small, dependency-light engine that persists requirements,
//! tasks, session state, blockers, and verification evidence under `.harness/`.
//! It is usable by a human or an agent and never requires an LLM.

pub mod audit;
pub mod cli;
pub mod context;
pub mod doctor;
pub mod error;
pub mod evaluate;
pub mod evidence;
pub mod gates;
pub mod graph;
pub mod handoff;
pub mod model;
pub mod review;
pub mod store;
pub mod tasks;
pub mod worktree;

pub use error::{HarnessError, Result};
pub use store::Harness;
