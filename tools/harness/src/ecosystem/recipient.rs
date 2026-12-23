//! Recipient validation for ecosystem mail.

use crate::error::{HarnessError, Result};
use crate::model::Recipient;

use super::state::{EcoSession, EcosystemState, SessionStatus};

pub(super) fn validate_recipient(
    state: &EcosystemState,
    to: &Recipient,
    sender: &str,
) -> Result<()> {
    match to {
        Recipient::Broadcast => Ok(()),
        Recipient::Agent { agent } => {
            let matches: Vec<&EcoSession> = state
                .sessions
                .values()
                .filter(|session| session.agent == *agent && session.status != SessionStatus::Left)
                .collect();
            match matches.len() {
                0 => Err(HarnessError::Usage(format!(
                    "unknown agent recipient {agent:?}"
                ))),
                1 if matches[0].session == sender => {
                    Err(HarnessError::Usage("cannot message yourself".to_owned()))
                }
                1 => Ok(()),
                _ => Err(HarnessError::Usage(format!(
                    "agent {agent:?} is ambiguous across repositories; address session:<id>"
                ))),
            }
        }
        Recipient::Session { session } => match state.sessions.get(session) {
            Some(target) if target.session == sender => {
                Err(HarnessError::Usage("cannot message yourself".to_owned()))
            }
            Some(target) if target.status == SessionStatus::Left => Err(HarnessError::Usage(
                format!("session {session:?} has left the ecosystem"),
            )),
            Some(_) => Ok(()),
            None => Err(HarnessError::Usage(format!(
                "unknown session recipient {session:?}"
            ))),
        },
    }
}
