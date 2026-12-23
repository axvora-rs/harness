//! Serializable harness data model.
//!
//! Every persisted structure is versioned with `schema` so that future
//! migrations can be explicit instead of silently reinterpreting old state.

mod agents;
mod collaboration;
mod config;
mod evidence;
mod goal;
mod goal_budget;
mod goal_support;
mod learning;
mod requirements;
mod skills;
mod tasks;

pub use agents::*;
pub use collaboration::*;
pub use config::*;
pub use evidence::*;
pub use goal::*;
pub use goal_budget::*;
pub use goal_support::*;
pub use learning::*;
pub use requirements::*;
pub use skills::*;
pub use tasks::*;

/// Current on-disk schema version for every harness document.
pub const SCHEMA: u32 = 1;

fn schema_default() -> u32 {
    SCHEMA
}

/// Serde default for flags that are enabled unless configured otherwise.
pub(super) fn default_true() -> bool {
    true
}
