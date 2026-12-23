//! CLI for ecosystem-wide collaboration.

use std::fs;

use crate::collaboration::identity;
use crate::ecosystem::{
    BoardKind, ClaimKind, ClaimRequest, EcoConfig, EcoMetrics, Ecosystem, EcosystemMarker,
    RecoveryReport, SessionView,
};
use crate::error::{HarnessError, Result};
use crate::model::{MessageKind, Recipient};
use crate::store::Harness;

use super::print_json;

mod args;
pub use args::EcoCommand;

fn ecosystem(h: &Harness) -> Result<Ecosystem> {
    Ecosystem::discover(h.root())
}

fn current(h: &Harness) -> Result<crate::collaboration::Identity> {
    identity(h)
}

fn repo_name(h: &Harness, repo: Option<String>) -> Result<String> {
    match repo {
        Some(repo) => Ok(repo),
        None => h
            .root()
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned)
            .ok_or_else(|| {
                HarnessError::Usage("cannot derive repository name; pass --repo".to_owned())
            }),
    }
}

fn recipient(value: &str) -> Result<Recipient> {
    let value = value.trim();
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
    if value.is_empty() {
        return Err(HarnessError::Usage("empty recipient".to_owned()));
    }
    Ok(Recipient::Agent {
        agent: value.to_owned(),
    })
}

fn print_metrics(metrics: &EcoMetrics) -> Result<()> {
    println!(
        "{}: {} bytes, {} sessions ({} live), {} active claims, {} records, {} board entries",
        metrics.ecosystem,
        metrics.state_bytes,
        metrics.sessions,
        metrics.live_sessions,
        metrics.active_claims,
        metrics.mailbox_records,
        metrics.board_entries
    );
    println!(
        "  context: {} chars, ~{} tokens (estimate); lock retries: {}",
        metrics.context_chars, metrics.estimated_context_tokens, metrics.lock_retries
    );
    Ok(())
}

fn print_sessions(sessions: &[SessionView]) {
    for session in sessions {
        println!(
            "{} {} [{}] {:?} claims={} last_seen={}",
            session.repo,
            session.agent,
            session.session,
            session.liveness,
            session.active_claims,
            session.last_seen
        );
    }
}

fn print_recovery(report: &RecoveryReport) {
    println!(
        "recovery{}: {} stale, {} recovered sessions, {} claims released",
        if report.dry_run { " (dry run)" } else { "" },
        report.stale_sessions.len(),
        report.recovered_sessions.len(),
        report.released_claims.len()
    );
}

/// Execute one ecosystem command.
pub(super) fn eco_command(h: &Harness, command: EcoCommand, json: bool) -> Result<()> {
    match command {
        EcoCommand::Init { root, id } => {
            let marker_path = root.join(crate::ecosystem::MARKER);
            if marker_path.exists() {
                return Err(HarnessError::Refused(format!(
                    "{} already exists",
                    marker_path.display()
                )));
            }
            let id = id.unwrap_or_else(|| {
                root.file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("ecosystem")
                    .to_owned()
            });
            fs::create_dir_all(&root)?;
            let marker = EcosystemMarker {
                schema: 1,
                id: id.clone(),
                coordination: EcoConfig::default(),
            };
            fs::write(&marker_path, toml::to_string_pretty(&marker)?)?;
            println!("initialized ecosystem {id} at {}", root.display());
            Ok(())
        }
        EcoCommand::Status { repo } => {
            let ecosystem = ecosystem(h)?;
            if let Some(repo) = &repo {
                ecosystem.authorize_repo(repo)?;
            }
            let sessions: Vec<SessionView> = ecosystem
                .sessions()?
                .into_iter()
                .filter(|session| repo.as_ref().is_none_or(|repo| &session.repo == repo))
                .collect();
            if json {
                return print_json(&serde_json::json!({
                    "ecosystem": ecosystem.id(),
                    "sessions": sessions,
                    "claims": ecosystem.claims(false)?,
                    "metrics": ecosystem.metrics()?,
                }));
            }
            println!(
                "ecosystem {} at {}",
                ecosystem.id(),
                ecosystem.root().display()
            );
            print_sessions(&sessions);
            print_metrics(&ecosystem.metrics()?)?;
            Ok(())
        }
        EcoCommand::Register {
            repo,
            ecosystem: eco,
        } => {
            let identity = current(h)?;
            let repo = repo_name(h, repo)?;
            let session = ecosystem(h)?.register(&identity.session, &identity.agent, &repo, eco)?;
            if json {
                return print_json(&session);
            }
            println!("registered {} {} in {repo}", session.agent, session.session);
            Ok(())
        }
        EcoCommand::Heartbeat => {
            let identity = current(h)?;
            let session = ecosystem(h)?.heartbeat(&identity.session)?;
            if json {
                return print_json(&session);
            }
            println!("heartbeat {} at {}", session.session, session.last_seen);
            Ok(())
        }
        EcoCommand::Leave => {
            let identity = current(h)?;
            let released = ecosystem(h)?.leave(&identity.session)?;
            println!("left ecosystem; released {released} claims");
            Ok(())
        }
        EcoCommand::Recover { dry_run } => {
            let report = ecosystem(h)?.recover(dry_run)?;
            if json {
                return print_json(&report);
            }
            print_recovery(&report);
            Ok(())
        }
        EcoCommand::Send {
            to,
            kind,
            subject,
            body,
            task,
            goal,
        } => {
            let identity = current(h)?;
            let kind = MessageKind::parse(&kind)
                .ok_or_else(|| HarnessError::Usage(format!("unknown message kind '{kind}'")))?;
            let id = ecosystem(h)?.send(
                &identity.session,
                recipient(&to)?,
                kind,
                &subject,
                &body,
                task,
                Vec::new(),
                goal,
            )?;
            println!("sent {id}");
            Ok(())
        }
        EcoCommand::Inbox { all, ack, full } => {
            let identity = current(h)?;
            let pending = ecosystem(h)?.inbox(&identity.session, all, ack)?;
            if json {
                return print_json(&pending);
            }
            if pending.is_empty() {
                println!("no pending ecosystem mail");
                return Ok(());
            }
            for entry in pending {
                println!(
                    "{} [{}] from {}@?: {}{}",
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
        EcoCommand::Ack { ids } => {
            let identity = current(h)?;
            let count = ecosystem(h)?.ack_messages(&identity.session, &ids)?;
            println!("acknowledged {count} messages");
            Ok(())
        }
        EcoCommand::Claim {
            repo,
            kind,
            scope,
            reason,
            ttl,
            takeover,
        } => {
            let identity = current(h)?;
            let kind = ClaimKind::parse(&kind)
                .ok_or_else(|| HarnessError::Usage(format!("unknown claim kind '{kind}'")))?;
            let mut request = ClaimRequest::new(identity.session, scope);
            request.repo = repo;
            request.kind = kind;
            request.reason = reason.unwrap_or_default();
            request.ttl_secs = ttl;
            request.takeover = takeover;
            let claim = ecosystem(h)?.acquire_claim(&request)?;
            if json {
                return print_json(&claim);
            }
            println!(
                "acquired {} for {} [{}]",
                claim.id,
                claim.repo.as_deref().unwrap_or("ecosystem"),
                claim.scope.join(", ")
            );
            Ok(())
        }
        EcoCommand::Release { id } => {
            let identity = current(h)?;
            let claim = ecosystem(h)?.release_claim(&id, &identity.session)?;
            if json {
                return print_json(&claim);
            }
            println!("released {id}");
            Ok(())
        }
        EcoCommand::Claims { all } => {
            let claims = ecosystem(h)?.claims(all)?;
            if json {
                return print_json(&claims);
            }
            for claim in claims {
                println!(
                    "{} {} [{}] {}: {}",
                    claim.id,
                    claim.agent,
                    claim.repo.as_deref().unwrap_or("ecosystem"),
                    claim.kind.as_str(),
                    claim.scope.join(", ")
                );
            }
            Ok(())
        }
        EcoCommand::Board { since, limit } => {
            let entries = ecosystem(h)?.board_read(since.unwrap_or(0), limit)?;
            if json {
                return print_json(&entries);
            }
            for entry in entries {
                println!(
                    "#{} [{}] {} {}: {}",
                    entry.seq,
                    entry.kind.as_str(),
                    entry.agent,
                    entry.repo.as_deref().unwrap_or("ecosystem"),
                    entry.summary
                );
            }
            Ok(())
        }
        EcoCommand::Post {
            kind,
            repo,
            summary,
            body,
            refs,
            supersedes,
        } => {
            let identity = current(h)?;
            let kind = BoardKind::parse(&kind)
                .ok_or_else(|| HarnessError::Usage(format!("unknown board kind '{kind}'")))?;
            let entry = ecosystem(h)?.board_append(
                kind,
                &identity.session,
                repo,
                &summary,
                &body,
                refs,
                supersedes,
            )?;
            if json {
                return print_json(&entry);
            }
            println!("posted #{} {}", entry.seq, entry.id);
            Ok(())
        }
        EcoCommand::Notify {
            repo,
            contract,
            summary,
            body,
            all,
        } => {
            let identity = current(h)?;
            let outcome = ecosystem(h)?.notify_contract_change(
                &identity.session,
                &repo,
                &contract,
                &summary,
                &body,
                all,
            )?;
            if json {
                return print_json(&outcome);
            }
            println!(
                "dependents: {}; delivered: {}; skipped: {}",
                outcome.dependents.join(", "),
                outcome.delivered.join(", "),
                outcome.skipped.join(", ")
            );
            Ok(())
        }
        EcoCommand::Metrics => {
            let metrics = ecosystem(h)?.metrics()?;
            if json {
                return print_json(&metrics);
            }
            print_metrics(&metrics)
        }
    }
}
