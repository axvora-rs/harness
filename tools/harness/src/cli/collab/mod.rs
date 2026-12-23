//! CLI for the cross-session collaboration fabric.

use super::{Harness, HarnessError, Result, print_json};
use crate::collaboration::{coordination, knowledge, messaging};
use crate::model::Recipient;

mod args;

pub use args::CollabCommand;

fn recipient(value: &str) -> Result<Recipient> {
    let value = value.trim();
    if value.is_empty() {
        return Err(HarnessError::Usage("empty recipient".to_owned()));
    }
    if value.len() > 160 || value.chars().any(char::is_control) {
        return Err(HarnessError::Usage("invalid recipient".to_owned()));
    }
    if value == "broadcast" {
        return Ok(Recipient::Broadcast);
    }
    if let Some(agent) = value.strip_prefix("agent:") {
        return Ok(Recipient::Agent {
            agent: agent.to_owned(),
        });
    }
    if let Some(session) = value.strip_prefix("session:") {
        return Ok(Recipient::Session {
            session: session.to_owned(),
        });
    }
    Ok(Recipient::Agent {
        agent: value.to_owned(),
    })
}

pub(super) fn collab_command(h: &Harness, command: CollabCommand, json: bool) -> Result<()> {
    match command {
        CollabCommand::Send {
            to,
            kind,
            subject,
            body,
            task,
        } => {
            let id = messaging::send(
                h,
                recipient(&to)?,
                kind.into(),
                &subject,
                &body,
                task,
                Vec::new(),
            )?;
            println!("sent {id}");
            Ok(())
        }
        CollabCommand::Inbox { all, ack, full } => {
            let pending = messaging::inbox(h, all, ack)?;
            if json {
                return print_json(
                    &pending
                        .iter()
                        .map(|entry| {
                            serde_json::json!({
                                "message": entry.message,
                                "read": entry.read,
                                "acked": ack,
                            })
                        })
                        .collect::<Vec<_>>(),
                );
            }
            if pending.is_empty() {
                println!("no pending coordination mail");
                return Ok(());
            }
            for entry in pending {
                println!(
                    "{} [{}] from {}: {}{}",
                    entry.message.id,
                    entry.message.kind.as_str(),
                    entry.message.from_agent,
                    entry.message.subject,
                    if entry.read { " (read)" } else { "" }
                );
                if full {
                    println!("{}", entry.message.body);
                }
            }
            Ok(())
        }
        CollabCommand::Ack { ids } => {
            let count = messaging::ack_messages(h, &ids)?;
            println!("acknowledged {count} messages");
            Ok(())
        }
        CollabCommand::Announce {
            summary,
            task,
            requirement,
            force,
        } => {
            let outcome = coordination::announce(h, &summary, task, requirement, force)?;
            if json {
                print_json(&serde_json::json!({
                    "intent": outcome.intent_id,
                    "overlaps": outcome.overlaps,
                }))
            } else {
                println!("announced {}", outcome.intent_id);
                if !outcome.overlaps.is_empty() {
                    println!("  forced over: {}", outcome.overlaps.join(", "));
                }
                Ok(())
            }
        }
        CollabCommand::ReleaseIntent { intent } => {
            let released = coordination::release_intent(h, intent.as_deref())?;
            println!("released {released} intents");
            Ok(())
        }
        CollabCommand::Status => {
            let status = coordination::status(h)?;
            if json {
                print_json(&serde_json::json!({
                    "identity": status.identity,
                    "peers": status.peers,
                    "intents": status.intents,
                    "unread": status.unread,
                }))
            } else {
                println!(
                    "this session: {} ({})",
                    status.identity.agent, status.identity.session
                );
                println!("  unread: {}", status.unread);
                for peer in status
                    .peers
                    .into_iter()
                    .filter(|peer| peer.session != status.identity.session)
                {
                    println!(
                        "  peer {} ({}){}{}",
                        peer.agent,
                        peer.session,
                        peer.active_task
                            .as_ref()
                            .map(|task| format!(" working {task}"))
                            .unwrap_or_default(),
                        if peer.stale { " [stale]" } else { "" }
                    );
                }
                for intent in status.intents {
                    println!(
                        "  intent {} {} ({}): {}",
                        intent.id, intent.agent, intent.session, intent.summary
                    );
                }
                Ok(())
            }
        }
        CollabCommand::Share {
            to,
            artifacts,
            note,
        } => {
            let id = knowledge::share(
                h,
                recipient(&to)?,
                artifacts,
                note.as_deref().unwrap_or_default(),
            )?;
            println!("shared as {id}");
            Ok(())
        }
        CollabCommand::Claim { task } => {
            let outcome = coordination::claim(h, &task)?;
            println!(
                "{} {} epoch {}",
                outcome.task,
                outcome.status.as_str(),
                outcome.epoch
            );
            Ok(())
        }
        CollabCommand::ReleaseTask { task } => {
            let id = coordination::release_task(h, &task)?;
            println!("{id} returned to the ready queue");
            Ok(())
        }
    }
}
