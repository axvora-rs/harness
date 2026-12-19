//! Serializable harness data model.
//!
//! Every persisted structure is versioned with `schema` so that future
//! migrations can be explicit instead of silently reinterpreting old state.

mod config;
mod evidence;
mod requirements;
mod skills;
mod tasks;

pub use config::*;
pub use evidence::*;
pub use requirements::*;
pub use skills::*;
pub use tasks::*;

/// Current on-disk schema version for every harness document.
pub const SCHEMA: u32 = 1;

fn schema_default() -> u32 {
    SCHEMA
}
