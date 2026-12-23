use std::path::PathBuf;

use clap::Subcommand;

/// Ecosystem-wide coordination commands.
#[derive(Subcommand, Debug)]
pub enum EcoCommand {
    /// Create `axvora-ecosystem.toml` at an explicit root.
    Init {
        root: PathBuf,
        #[arg(long)]
        id: Option<String>,
    },
    /// Show sessions, active claims, and metrics.
    Status {
        #[arg(long)]
        repo: Option<String>,
    },
    /// Register or refresh this session for a repository.
    Register {
        #[arg(long)]
        repo: Option<String>,
        /// Allow ecosystem-wide claims from this session.
        #[arg(long)]
        ecosystem: bool,
    },
    /// Refresh this session's heartbeat.
    Heartbeat,
    /// Leave the ecosystem and release this session's claims.
    Leave,
    /// Reclaim claims from sessions proven dead.
    Recover {
        #[arg(long)]
        dry_run: bool,
    },
    /// Send a durable coordination message.
    Send {
        #[arg(long)]
        to: String,
        #[arg(long, default_value = "note")]
        kind: String,
        #[arg(long)]
        subject: String,
        #[arg(long, default_value = "")]
        body: String,
        #[arg(long)]
        task: Option<String>,
        #[arg(long)]
        goal: Option<String>,
    },
    /// Read this session's mailbox.
    Inbox {
        #[arg(long)]
        all: bool,
        #[arg(long)]
        ack: bool,
        #[arg(long)]
        full: bool,
    },
    /// Acknowledge messages.
    Ack { ids: Vec<String> },
    /// Acquire a repository or ecosystem claim.
    Claim {
        #[arg(long)]
        repo: Option<String>,
        #[arg(long, default_value = "file")]
        kind: String,
        #[arg(long = "scope", required = true)]
        scope: Vec<String>,
        #[arg(long)]
        reason: Option<String>,
        #[arg(long)]
        ttl: Option<u64>,
        #[arg(long)]
        takeover: bool,
    },
    /// Release one claim.
    Release { id: String },
    /// List claims.
    Claims {
        #[arg(long)]
        all: bool,
    },
    /// Read the shared board.
    Board {
        #[arg(long)]
        since: Option<u64>,
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Append a board entry.
    Post {
        #[arg(long, default_value = "note")]
        kind: String,
        #[arg(long)]
        repo: Option<String>,
        summary: String,
        #[arg(long, default_value = "")]
        body: String,
        #[arg(long = "ref")]
        refs: Vec<String>,
        #[arg(long)]
        supersedes: Option<String>,
    },
    /// Notify dependent repositories of a contract change.
    Notify {
        #[arg(long)]
        repo: String,
        #[arg(long)]
        contract: String,
        #[arg(long)]
        summary: String,
        #[arg(long, default_value = "")]
        body: String,
        /// Notify every other repository instead of graph dependents.
        #[arg(long)]
        all: bool,
    },
    /// Print coordination metrics.
    Metrics,
}
