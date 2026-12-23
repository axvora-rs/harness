//! Resolve, launch, and supervise one execution.

use std::{
    collections::BTreeSet,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

use serde::Serialize;

use crate::{
    context::task_context::assemble_task_context,
    contracts::Capability,
    error::{HarnessError, Result},
    model::DataClassification,
    store::{Harness, now_rfc3339, plus_seconds},
    tasks,
};

use super::{
    EXECUTION_SCHEMA, ExecutionRecord, ExecutionStatus, MAX_MESSAGE_BYTES, cancel_requested,
    create_running, finish, new_id, performance, runtime_to_harness,
};
use crate::agents::{
    ids::{ModelAlias, RuntimeId},
    registry::AgentRegistry,
    routing::{RouteDecision, RouteRequest, resolve},
    runtime::{
        ExecutionOutcome, ExecutionPlan, ExecutionRequest, RuntimeError, SessionRequest, Usage,
    },
};

const POLL_INTERVAL: Duration = Duration::from_millis(25);

#[derive(Clone, Debug, Default)]
pub struct RunOptions {
    pub agent: Option<String>,
    pub task: Option<String>,
    pub prompt: Option<String>,
    pub task_kind: Option<String>,
    pub classification_hint: Option<String>,
    pub required: Vec<Capability>,
    pub data_classification: Option<DataClassification>,
    pub context_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub timeout: Option<Duration>,
    pub context_profile: Option<String>,
    pub dry_run: bool,
    /// Task-scoped capability surface from adaptive routing.
    pub scope: Option<crate::opencode::TaskScope>,
}

/// Report returned to the CLI. `output` is untrusted agent text.
#[derive(Debug, Serialize)]
pub struct RunReport {
    pub decision: RouteDecision,
    pub plan: Option<ExecutionPlan>,
    pub execution: Option<ExecutionRecord>,
    pub output: Option<String>,
}

fn bounded_message(message: &str) -> String {
    message.chars().take(MAX_MESSAGE_BYTES).collect()
}

fn record_for(
    id: String,
    plan: &ExecutionPlan,
    request: &ExecutionRequest,
    task: Option<String>,
    session: String,
) -> ExecutionRecord {
    let now = now_rfc3339();
    ExecutionRecord {
        schema: EXECUTION_SCHEMA,
        id,
        agent: plan.agent.to_string(),
        runtime: plan.runtime.to_string(),
        model: plan.model.to_string(),
        provider: plan.provider.clone(),
        external: plan.external,
        data_classification: request.data_classification,
        task,
        session,
        status: ExecutionStatus::Running,
        started_at: now.clone(),
        updated_at: now,
        deadline: plus_seconds(plan.timeout.as_secs().max(1)),
        exit_code: None,
        event_count: 0,
        duration_ms: None,
        usage: Usage::Unknown,
        message: None,
    }
}

fn apply_outcome(mut record: ExecutionRecord, outcome: &ExecutionOutcome) -> ExecutionRecord {
    record.status = if outcome.success {
        ExecutionStatus::Succeeded
    } else {
        ExecutionStatus::Failed
    };
    record.exit_code = outcome.exit_code;
    record.event_count = outcome.event_count;
    record.usage = outcome.usage.clone();
    record
}

/// Resolve, authorize, launch, and supervise one agent execution.
pub fn run(h: &Harness, options: RunOptions) -> Result<RunReport> {
    let registry = AgentRegistry::load(h.root(), &h.config_file);
    if !registry.is_valid() {
        let errors: Vec<_> = registry
            .issues()
            .iter()
            .filter(|issue| issue.severity == crate::agents::registry::IssueSeverity::Error)
            .map(|issue| issue.message.clone())
            .take(5)
            .collect();
        return Err(HarnessError::Config(format!(
            "agent configuration has errors: {}",
            errors.join("; ")
        )));
    }
    let prompt = match options.prompt {
        Some(prompt) if !prompt.trim().is_empty() => prompt,
        Some(_) => return Err(HarnessError::Usage("prompt is empty".to_owned())),
        None => {
            let task = options
                .task
                .as_deref()
                .ok_or_else(|| HarnessError::Usage("pass --prompt or --task".to_owned()))?;
            assemble_task_context(h, Some(task), options.context_profile.as_deref())?.content
        }
    };
    let data_classification = options
        .data_classification
        .unwrap_or(registry.routing().default_data_classification);
    let route_request = RouteRequest {
        task_kind: options.task_kind.clone(),
        classification_hint: options.classification_hint.clone(),
        required: options.required.iter().copied().collect(),
        data_classification,
        context_tokens: options.context_tokens,
        output_tokens: options.output_tokens,
        explicit_agent: options.agent.clone(),
        performance: performance(h)?,
    };
    let decision = resolve(&registry, &route_request);
    let Some(agent_id) = decision.selected.clone() else {
        if options.dry_run {
            return Ok(RunReport {
                decision,
                plan: None,
                execution: None,
                output: None,
            });
        }
        return Err(HarnessError::Blocked(explain(&decision)));
    };
    let agent = registry
        .agent(&agent_id)
        .ok_or_else(|| HarnessError::Config(format!("agent {agent_id} disappeared")))?;
    let runtime_id = agent
        .definition
        .runtime
        .as_ref()
        .and_then(|runtime| RuntimeId::new(runtime.clone()).ok())
        .ok_or_else(|| HarnessError::Config("selected agent has no runtime".to_owned()))?;
    let runtime = registry
        .runtime(&runtime_id)
        .ok_or_else(|| HarnessError::Config("selected runtime disappeared".to_owned()))?;
    let model_alias = agent
        .definition
        .model
        .as_ref()
        .and_then(|alias| ModelAlias::new(alias.clone()).ok())
        .and_then(|alias| registry.model(&alias))
        .ok_or_else(|| HarnessError::Config("selected model disappeared".to_owned()))?;
    let adapter = registry.adapter(&runtime_id)?;
    let timeout = options
        .timeout
        .unwrap_or_else(|| Duration::from_secs(runtime.settings.timeout_secs));
    let profile = agent.definition.profile.clone();
    let request = ExecutionRequest {
        agent: agent_id.clone(),
        runtime: runtime_id.clone(),
        model: model_alias.model.clone(),
        prompt,
        project_root: h.root().to_path_buf(),
        profile,
        session: SessionRequest::New,
        worktree: false,
        isolated_workspace: false,
        timeout,
        max_output_bytes: runtime.settings.max_output_bytes,
        data_classification,
        scope: options.scope.clone(),
    };
    let plan = adapter.plan(&request).map_err(runtime_to_harness)?;
    if options.dry_run {
        return Ok(RunReport {
            decision,
            plan: Some(plan),
            execution: None,
            output: None,
        });
    }

    if let Some(task) = &options.task {
        tasks::start(h, Some(task))?;
    }
    let snapshot = h.snapshot_full()?;
    let session = h.current_session_id()?;
    let worktree = options
        .task
        .as_deref()
        .and_then(|task| snapshot.tasks.by_id(task))
        .and_then(|task| task.lease.as_ref())
        .and_then(|lease| lease.worktree_path.clone())
        .filter(|path| PathBuf::from(path).is_dir());
    let request = ExecutionRequest {
        project_root: worktree
            .as_ref()
            .map(PathBuf::from)
            .unwrap_or_else(|| h.root().to_path_buf()),
        worktree: false,
        isolated_workspace: worktree.is_some(),
        ..request
    };
    let plan = adapter.plan(&request).map_err(runtime_to_harness)?;
    let id = new_id();
    let mut record = record_for(id.clone(), &plan, &request, options.task.clone(), session);
    create_running(h, &record, h.config_file.execution.max_concurrent_agents)?;
    let started = Instant::now();

    let mut running = match adapter.launch(request).map_err(runtime_to_harness) {
        Ok(running) => running,
        Err(error) => {
            record.status = ExecutionStatus::Failed;
            record.duration_ms = Some(elapsed_ms(started));
            record.message = Some(bounded_message(&error.to_string()));
            finish(h, record)?;
            return Err(HarnessError::State(format!(
                "agent could not start: {error}"
            )));
        }
    };

    loop {
        if cancel_requested(h, &id) {
            let cancelled = running.cancel();
            record.status = if cancelled.is_ok() {
                ExecutionStatus::Cancelled
            } else {
                ExecutionStatus::Failed
            };
            record.duration_ms = Some(elapsed_ms(started));
            record.message = Some(match cancelled {
                Ok(()) => "cancelled by request".to_owned(),
                Err(error) => bounded_message(&format!("cancellation cleanup failed: {error}")),
            });
            finish(h, record.clone())?;
            return Ok(RunReport {
                decision,
                plan: Some(plan),
                execution: Some(record),
                output: None,
            });
        }
        match running.try_wait() {
            Ok(Some(outcome)) => {
                record = apply_outcome(record, &outcome);
                record.duration_ms = Some(elapsed_ms(started));
                finish(h, record.clone())?;
                return Ok(RunReport {
                    decision,
                    plan: Some(plan),
                    execution: Some(record),
                    output: Some(outcome.text),
                });
            }
            Ok(None) => thread::sleep(POLL_INTERVAL),
            Err(error) => {
                record.status = match &error {
                    RuntimeError::TimedOut => ExecutionStatus::TimedOut,
                    RuntimeError::Cancelled => ExecutionStatus::Cancelled,
                    _ => ExecutionStatus::Failed,
                };
                record.duration_ms = Some(elapsed_ms(started));
                record.message = Some(bounded_message(&error.to_string()));
                finish(h, record)?;
                return Err(HarnessError::State(format!(
                    "agent execution failed: {error}"
                )));
            }
        }
    }
}

fn explain(decision: &RouteDecision) -> String {
    let mut text = format!("no eligible agent: {}", decision.summary());
    for candidate in decision
        .candidates
        .iter()
        .filter(|candidate| !candidate.accepted)
    {
        let reasons: BTreeSet<_> = candidate.reasons.iter().map(|reason| reason.code).collect();
        text.push_str(&format!("; {} rejected ({reasons:?})", candidate.agent));
    }
    for note in &decision.notes {
        text.push_str(&format!("; {:?}: {}", note.code, note.detail));
    }
    text
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}
