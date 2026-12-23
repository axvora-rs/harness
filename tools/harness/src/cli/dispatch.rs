//! Command routing: one arm per CLI command, delegating to its use case.

use crate::error::Result;
use crate::store::Harness;

use super::{
    AppCommand, collab, context, eco, goal, learn, lifecycle, recipe, records, route, session,
    spec, topology,
};

pub(super) fn dispatch(h: &Harness, command: AppCommand, json: bool) -> Result<()> {
    match command {
        AppCommand::Init => Ok(()),
        AppCommand::Collab { command } => collab::collab_command(h, command, json),
        AppCommand::Ecosystem { command } => eco::eco_command(h, command, json),
        AppCommand::Goal { command } => goal::goal_command(h, command, json),
        AppCommand::Plugin { command } => super::plugin::package_command(h.root(), command, json),
        #[cfg(feature = "mcp")]
        AppCommand::Mcp {
            command: super::McpCommand::Serve,
        } => super::mcp::serve(h.root()),
        AppCommand::Status => lifecycle::status(h, json),
        AppCommand::Sync => lifecycle::sync(h),
        AppCommand::Next { task } => lifecycle::next(h, task),
        AppCommand::Context {
            action,
            task,
            profile,
        } => context::dispatch(h, action, task, profile, json),
        AppCommand::Check { tier, task } => lifecycle::check(h, tier.into(), task),
        AppCommand::Verify {
            task,
            gates,
            dry_run,
        } => lifecycle::verify(h, task, gates, dry_run),
        AppCommand::Review {
            task,
            pass,
            fail,
            reviewer,
            findings,
        } => lifecycle::review(h, task, pass, fail, reviewer, findings),
        AppCommand::Doctor => session::doctor(h, json),
        AppCommand::Evaluate => session::evaluate(h),
        AppCommand::Gc { dry_run } => records::gc(h, dry_run),
        AppCommand::Audit => session::audit(h, json),
        AppCommand::ReleaseCheck { run_gates } => session::release_check(h, run_gates),
        AppCommand::WorkspaceCheck => session::workspace_check(h),
        AppCommand::Resume => session::resume(h),
        AppCommand::Handoff { notes, print } => session::handoff(h, notes, print),
        AppCommand::Task { command } => records::task_command(h, command, json),
        AppCommand::Evidence { command } => records::evidence_command(h, command, json),
        AppCommand::Lesson { command } => records::lesson_command(h, command, json),
        AppCommand::Capability { command } => spec::capability_command(h, command, json),
        AppCommand::Spec { command } => spec::spec_command(h, command, json),
        AppCommand::Learn { command } => learn::learn_command(h, command, json),
        AppCommand::Agent { command } => super::agent::agent_command(h, command, json),
        AppCommand::Topology { command } => topology::topology_command(h, command, json),
        AppCommand::Recipe { command } => recipe::recipe_command(h, command, json),
        AppCommand::Route { command } => route::route_command(h, command, json),
    }
}
