//! Command routing: one arm per CLI command, delegating to its use case.

use crate::error::Result;
use crate::store::Harness;

use super::{
    Command, collab, context, eco, goal, learn, lifecycle, recipe, records, route, session, spec,
    topology,
};

pub(super) fn dispatch(h: &Harness, command: Command, json: bool) -> Result<()> {
    match command {
        Command::Init => Ok(()),
        Command::Collab { command } => collab::collab_command(h, command, json),
        Command::Ecosystem { command } => eco::eco_command(h, command, json),
        Command::Goal { command } => goal::goal_command(h, command, json),
        Command::Plugin { command } => super::plugin::package_command(h.root(), command, json),
        #[cfg(feature = "mcp")]
        Command::Mcp {
            command: super::McpCommand::Serve,
        } => super::mcp::serve(h.root()),
        Command::Status => lifecycle::status(h, json),
        Command::Sync => lifecycle::sync(h),
        Command::Next { task } => lifecycle::next(h, task),
        Command::Context {
            action,
            task,
            profile,
        } => context::dispatch(h, action, task, profile, json),
        Command::Check { tier, task } => lifecycle::check(h, tier.into(), task),
        Command::Verify {
            task,
            gates,
            dry_run,
        } => lifecycle::verify(h, task, gates, dry_run),
        Command::Review {
            task,
            pass,
            fail,
            reviewer,
            findings,
        } => lifecycle::review(h, task, pass, fail, reviewer, findings),
        Command::Doctor => session::doctor(h, json),
        Command::Evaluate => session::evaluate(h),
        Command::Gc { dry_run } => records::gc(h, dry_run),
        Command::Audit => session::audit(h, json),
        Command::ReleaseCheck { run_gates } => session::release_check(h, run_gates),
        Command::WorkspaceCheck => session::workspace_check(h),
        Command::Resume => session::resume(h),
        Command::Handoff { notes, print } => session::handoff(h, notes, print),
        Command::Task { command } => records::task_command(h, command, json),
        Command::Evidence { command } => records::evidence_command(h, command, json),
        Command::Lesson { command } => records::lesson_command(h, command, json),
        Command::Capability { command } => spec::capability_command(h, command, json),
        Command::Spec { command } => spec::spec_command(h, command, json),
        Command::Learn { command } => learn::learn_command(h, command, json),
        Command::Agent { command } => super::agent::agent_command(h, command, json),
        Command::Topology { command } => topology::topology_command(h, command, json),
        Command::Recipe { command } => recipe::recipe_command(h, command, json),
        Command::Route { command } => route::route_command(h, command, json),
    }
}
