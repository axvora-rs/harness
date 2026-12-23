//! Connect the durable execution ledger to the existing agent runtime.
//!
//! The harness owns task lifecycle, leases, budgets, and settlement; the
//! runtime only runs the validated prompt. No new subprocess engine is added.

use std::time::Duration;

use crate::agents::execution::{self, RunOptions};
use crate::agents::runtime::Usage;
use crate::error::{HarnessError, Result};
use crate::model::UsageBasis;
use crate::store::Harness;

use super::execute::{self, FinishRequest, Outcome};

/// One runtime-backed continuation.
#[derive(Clone, Debug)]
pub struct RunRequest {
    pub agent: Option<String>,
    pub tokens: u64,
    pub calls: u64,
    pub timeout_secs: Option<u64>,
}

/// What the runtime-backed attempt produced.
#[derive(Clone, Debug, serde::Serialize)]
pub struct RunOutcome {
    pub execution: String,
    pub runtime_execution: Option<String>,
    pub task: String,
    pub task_status: String,
    pub success: bool,
    pub basis: UsageBasis,
    pub output_chars: usize,
    pub usage_entry: Option<String>,
}

/// Map provider usage to the goal ledger's accounting basis.
///
/// Token counts are what the runtime reported; monetary cost stays in the
/// runtime execution record, which is the authoritative source for it.
pub fn usage_basis(usage: &Usage) -> (UsageBasis, u64, u64) {
    match usage {
        Usage::Reported {
            input_tokens,
            output_tokens,
            ..
        } => (UsageBasis::Measured, *input_tokens, *output_tokens),
        Usage::Unknown => (UsageBasis::Unknown, 0, 0),
    }
}

/// True only when the runtime error proves no process could have executed.
///
/// Routing, authorization, configuration, and discovery failures happen before
/// process creation. Adapter, timeout, cancellation, IO, and lock errors are
/// ambiguous and must keep conservative unknown accounting.
pub fn is_conclusive_pre_execution(error: &HarnessError) -> bool {
    use crate::agents::runtime::RuntimeError;
    match error {
        HarnessError::Config(_)
        | HarnessError::Usage(_)
        | HarnessError::Blocked(_)
        | HarnessError::Refused(_) => true,
        HarnessError::Agent(runtime) => matches!(
            runtime,
            RuntimeError::UnsupportedRuntimeKind(_)
                | RuntimeError::UnsupportedProvider(_)
                | RuntimeError::UnauthorizedProvider(_)
                | RuntimeError::DataClassificationDenied { .. }
                | RuntimeError::UnsupportedCapability(_)
                | RuntimeError::DiscoveryUnsupported(_)
                | RuntimeError::DiscoveryFailed(_)
                | RuntimeError::HealthUnavailable(_)
                | RuntimeError::InvalidConfiguration(_)
                | RuntimeError::InvalidRequest(_)
        ),
        _ => false,
    }
}

/// Execute one ready task through the existing runtime and settle the ledger.
///
/// A runtime error is not assumed to be free: the attempt is interrupted and
/// its hold is settled as unknown usage.
pub fn run(h: &Harness, id: &str, request: RunRequest) -> Result<RunOutcome> {
    let ticket = execute::begin(h, id, request.tokens, request.calls)?;
    let scope = task_scope_from_prompt(&ticket.prompt)?;
    let options = RunOptions {
        agent: request.agent,
        task: None,
        prompt: Some(ticket.prompt.text.clone()),
        timeout: request.timeout_secs.map(Duration::from_secs),
        scope: Some(scope),
        ..RunOptions::default()
    };
    let report = match execution::run(h, options) {
        Ok(report) => report,
        Err(error) => {
            if is_conclusive_pre_execution(&error) {
                // No process could have run: release the hold instead of
                // charging unknown usage.
                let _ = super::recovery::abort(
                    h,
                    id,
                    &ticket.id,
                    &format!("runtime refused before execution: {error}"),
                );
            } else {
                // A process may have run: never assume zero consumption.
                let _ = execute::finish(
                    h,
                    id,
                    FinishRequest {
                        execution: ticket.id,
                        outcome: Outcome::Interrupted,
                        basis: UsageBasis::Unknown,
                        input_tokens: 0,
                        cached_input_tokens: 0,
                        output_tokens: 0,
                        model_calls: 1,
                        attempts: 1,
                        duration_ms: 0,
                        note: Some(format!("runtime error: {error}")),
                    },
                );
            }
            return Err(error);
        }
    };
    let record = report.execution;
    let success = record
        .as_ref()
        .is_some_and(|record| record.status == execution::ExecutionStatus::Succeeded);
    let (basis, input_tokens, output_tokens) = record
        .as_ref()
        .map(|record| usage_basis(&record.usage))
        .unwrap_or((UsageBasis::Unknown, 0, 0));
    let finished = execute::finish(
        h,
        id,
        FinishRequest {
            execution: ticket.id,
            outcome: if success {
                Outcome::Succeeded
            } else {
                Outcome::Failed
            },
            basis,
            input_tokens,
            cached_input_tokens: 0,
            output_tokens,
            model_calls: 1,
            attempts: 1,
            duration_ms: record
                .as_ref()
                .and_then(|record| record.duration_ms)
                .unwrap_or(0),
            note: record
                .as_ref()
                .and_then(|record| record.message.clone())
                .or_else(|| Some("runtime execution".to_owned())),
        },
    )?;
    Ok(RunOutcome {
        execution: finished.execution.id,
        runtime_execution: record.map(|record| record.id),
        task: finished.task,
        task_status: finished.task_status,
        success,
        basis,
        output_chars: report
            .output
            .as_ref()
            .map_or(0, |text| text.chars().count()),
        usage_entry: finished.usage_entry,
    })
}

/// Refuse runtime invocation when no agent can be resolved.
pub fn require_runtime(h: &Harness, agent: Option<&str>) -> Result<()> {
    if h.config.agents.is_empty() && h.config.runtimes.is_empty() {
        return Err(HarnessError::Config(format!(
            "no agent runtime is configured{}",
            agent
                .map(|agent| format!(" for {agent}"))
                .unwrap_or_default()
        )));
    }
    Ok(())
}

/// Revalidate the routed task scope immediately before execution.
///
/// The scope was assembled once by the capability router and carried with the
/// validated prompt. Revalidating here catches a stale or tampered selection;
/// a failed route is never replaced by an empty default.
fn task_scope_from_prompt(
    prompt: &crate::goal::ContinuationPrompt,
) -> Result<crate::opencode::TaskScope> {
    let scope = prompt.scope.clone();
    scope
        .validate()
        .map_err(|error| HarnessError::Config(format!("invalid routed task scope: {error}")))?;
    Ok(scope)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::*;

    #[test]
    fn routed_prompt_becomes_a_bounded_task_scope() {
        let temp = tempfile::tempdir().expect("tempdir");
        let skill_dir = temp.path().join(".agents/skills/tenancy");
        std::fs::create_dir_all(&skill_dir).expect("skill dir");
        let prompt = crate::goal::ContinuationPrompt {
            id: "P-1".to_owned(),
            goal: "G-1".to_owned(),
            goal_revision: 0,
            session: "S-1".to_owned(),
            task: None,
            skills: vec![crate::goal::SelectedSkill {
                name: "tenancy".to_owned(),
                source: "project:.agents/skills/tenancy".to_owned(),
                activation: vec!["tenancy".to_owned()],
            }],
            routing: crate::model::RoutingEvidence::default(),
            scope: crate::opencode::TaskScope::new().with_skill("tenancy", &skill_dir),
            context_fingerprint: "f".to_owned(),
            generated_at: "t".to_owned(),
            text: "prompt".to_owned(),
            validation: crate::goal::PromptValidation::default(),
        };
        let scope = task_scope_from_prompt(&prompt).expect("scope");
        let exposure = scope.exposure();
        assert_eq!(exposure.skills, ["tenancy"]);
        assert!(!exposure.runtime_verified);
    }

    #[test]
    fn pre_execution_classification_is_conservative() {
        use crate::agents::runtime::RuntimeError;
        assert!(is_conclusive_pre_execution(&HarnessError::Config(
            "x".to_owned()
        )));
        assert!(is_conclusive_pre_execution(&HarnessError::Blocked(
            "x".to_owned()
        )));
        assert!(is_conclusive_pre_execution(&HarnessError::Agent(
            RuntimeError::UnauthorizedProvider("p".to_owned())
        )));
        assert!(!is_conclusive_pre_execution(&HarnessError::Agent(
            RuntimeError::TimedOut
        )));
        assert!(!is_conclusive_pre_execution(&HarnessError::Agent(
            RuntimeError::Cancelled
        )));
        assert!(!is_conclusive_pre_execution(&HarnessError::Io(
            std::io::Error::other("x")
        )));
    }

    #[test]
    fn reported_usage_is_measured_and_unknown_stays_unknown() {
        let reported = Usage::Reported {
            input_tokens: 120,
            output_tokens: 30,
            cost: Some(0.01),
        };
        assert_eq!(usage_basis(&reported), (UsageBasis::Measured, 120, 30));
        assert_eq!(usage_basis(&Usage::Unknown), (UsageBasis::Unknown, 0, 0));
    }
}
