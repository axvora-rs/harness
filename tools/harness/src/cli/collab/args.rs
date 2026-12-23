//! Clap arguments for the collaboration fabric.

use clap::{Subcommand, ValueEnum};

use crate::model::MessageKind;

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum MessageKindArg {
    Note,
    Request,
    Decision,
    Handoff,
}

impl From<MessageKindArg> for MessageKind {
    fn from(value: MessageKindArg) -> Self {
        match value {
            MessageKindArg::Note => Self::Note,
            MessageKindArg::Request => Self::Request,
            MessageKindArg::Decision => Self::Decision,
            MessageKindArg::Handoff => Self::Handoff,
        }
    }
}

/// Cross-session coordination commands.
#[derive(Subcommand, Debug)]
pub enum CollabCommand {
    /// Send a coordination message.
    Send {
        /// `broadcast`, `agent:<name>`, `session:<id>`, or a bare agent name.
        #[arg(long)]
        to: String,
        #[arg(long, value_enum, default_value_t = MessageKindArg::Note)]
        kind: MessageKindArg,
        #[arg(long)]
        subject: String,
        #[arg(long)]
        body: String,
        #[arg(long)]
        task: Option<String>,
    },
    /// Read this session's pending mailbox.
    Inbox {
        /// Include already-read messages.
        #[arg(long)]
        all: bool,
        /// Mark every shown message read and acknowledged.
        #[arg(long)]
        ack: bool,
        /// Print message bodies.
        #[arg(long)]
        full: bool,
    },
    /// Acknowledge specific messages.
    Ack { ids: Vec<String> },
    /// Announce intended work to de-conflict with peers.
    Announce {
        summary: String,
        #[arg(long)]
        task: Option<String>,
        #[arg(long)]
        requirement: Option<String>,
        /// Proceed despite overlapping peer work after coordinating.
        #[arg(long)]
        force: bool,
    },
    /// Release one intent or all of this session's intents.
    ReleaseIntent { intent: Option<String> },
    /// Show peer sessions, active intents, and unread mail.
    Status,
    /// Share ACTIVE verified knowledge by reference.
    Share {
        #[arg(long)]
        to: String,
        #[arg(long = "artifact")]
        artifacts: Vec<String>,
        #[arg(long)]
        note: Option<String>,
    },
    /// Claim a task through the existing lease mechanism.
    Claim { task: String },
    /// Release this session's task lease.
    ReleaseTask { task: String },
}
