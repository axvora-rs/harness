//! Command-line interface.
//!
//! `cli.rs` is the module root: argument types live in [`args`] and [`values`],
//! routing in `dispatch`, and each command group in its own module.

use clap::Parser;
use serde::Serialize;

use crate::error::{HarnessError, Result};
use crate::store::Harness;

mod agent;
mod args;
mod collab;
mod context;
mod dispatch;
mod eco;
mod goal;
mod learn;
mod lifecycle;
#[cfg(feature = "mcp")]
mod mcp;
mod plugin;
mod plugin_args;
mod recipe;
mod records;
mod route;
mod session;
mod spec;
mod topology;
mod values;

pub use args::*;
pub use collab::CollabCommand;
pub use context::{AppContextAction, ContextAction};
pub use eco::EcoCommand;
pub use goal::GoalCommand;
pub use plugin_args::AppPluginCommand;
pub use route::RouteCommand;
pub use values::*;

pub(crate) fn print_json<T: Serialize>(value: &T) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

/// Parse a user-supplied AXVORA version.
pub(super) fn parse_version(raw: &str) -> Result<crate::capability::Version> {
    crate::capability::Version::parse(raw).ok_or_else(|| {
        HarnessError::Usage(format!(
            "invalid version '{raw}' (expected MAJOR.MINOR.PATCH)"
        ))
    })
}

/// Parse arguments and execute one command.
pub fn run() -> Result<()> {
    let cli = Cli::parse();
    let Cli {
        json,
        root,
        agent,
        command,
    } = cli;
    let root = match root {
        Some(root) => root,
        None => std::env::current_dir()?,
    };

    #[cfg(feature = "mcp")]
    if agent.is_some() && matches!(command, AppCommand::Mcp { .. }) {
        return Err(HarnessError::Refused(
            "MCP assigns a private session identity; remove --agent".to_owned(),
        ));
    }

    #[cfg(feature = "mcp")]
    if matches!(command, AppCommand::Mcp { .. }) {
        return mcp::serve(&root);
    }

    // Plugin negotiation is stateless admission+negotiation; it must not
    // depend on (or mutate) project harness state.
    if let AppCommand::Plugin {
        command:
            AppPluginCommand::Negotiate {
                program,
                args,
                allow,
                require,
                capability,
                timeout_secs,
                sandbox_write,
                sandbox_read,
                no_network,
                no_sandbox,
            },
    } = command
    {
        return plugin::negotiate(
            &root,
            plugin::NegotiateArgs {
                program,
                args,
                allow,
                require,
                capability,
                timeout_secs,
                sandbox_write,
                sandbox_read,
                no_network,
                no_sandbox,
            },
            json,
        );
    }

    if let AppCommand::Plugin {
        command: AppPluginCommand::Hook { client, event },
    } = command
    {
        return plugin::hook(&root, client, event);
    }

    if matches!(command, AppCommand::Init) {
        let report = crate::store::init(&root)?;
        if json {
            print_json(&serde_json::json!({
                "created": report.created,
                "existing": report.existing,
            }))?;
        } else {
            println!("harness initialized at {}", root.join(".harness").display());
            for name in report.created {
                println!("  created {name}");
            }
            for name in report.existing {
                println!("  kept {name}");
            }
        }
        return Ok(());
    }

    let h = Harness::open(&root)?;
    if let Some(agent) = &agent {
        h.ensure_session(Some(agent))?;
    }
    let result = dispatch::dispatch(&h, command, json);
    for warning in h.take_warnings() {
        eprintln!("warning: {warning}");
    }
    result
}
