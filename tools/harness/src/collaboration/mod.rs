//! Cross-session collaboration fabric for concurrent AXVORA development.
//!
//! Coordination state lives in `state.json` and is committed through the
//! existing snapshot journal. Messages are untrusted data: they cannot change
//! task leases, evidence, learning approval, scope, or policy.

pub mod context;
pub mod coordination;
pub mod knowledge;
pub mod messaging;

use jiff::{Span, Timestamp};
use serde::Serialize;

use crate::error::{HarnessError, Result};
use crate::store::Harness;

/// The session and agent identity of this harness process.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    pub session: String,
    pub agent: String,
}

/// Resolve this process's session identity from the existing session store.
pub fn identity(h: &Harness) -> Result<Identity> {
    if let Some((session, agent)) = h.current_identity()? {
        return Ok(Identity { session, agent });
    }
    let session = h.ensure_session(None)?;
    let snapshot = h.snapshot_full()?;
    let agent = snapshot
        .state
        .sessions
        .values()
        .find(|info| info.id == session)
        .and_then(|info| info.agent.clone())
        .unwrap_or_else(|| "unknown".to_owned());
    Ok(Identity { session, agent })
}

/// Fail unless collaboration is enabled and configured within bounds.
pub fn require_enabled(h: &Harness) -> Result<()> {
    h.config_file.collaboration.validate()?;
    if h.config_file.collaboration.enabled {
        Ok(())
    } else {
        Err(HarnessError::Config(
            "collaboration is disabled in .harness/config.toml".to_owned(),
        ))
    }
}

/// RFC 3339 cutoff for retention pruning.
pub fn retention_cutoff(days: u64) -> String {
    Timestamp::now()
        .checked_sub(Span::new().days(days.min(i64::MAX as u64) as i64))
        .map(|timestamp| timestamp.to_string())
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_owned())
}

/// Compact timestamp used in coordination ids.
pub fn id_stamp() -> String {
    crate::store::now_rfc3339()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(14)
        .collect()
}
