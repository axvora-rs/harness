//! Resolution, execution records, and workflow planning.

use super::*;

pub(super) struct ResolveArgs {
    pub(super) task: Option<String>,
    pub(super) kind: Option<String>,
    pub(super) hint: Option<String>,
    pub(super) data: Option<DataClassArg>,
    pub(super) require: Vec<String>,
    pub(super) agent: Option<String>,
    pub(super) context_tokens: Option<u64>,
    pub(super) output_tokens: Option<u64>,
}

pub(super) fn resolve_command(h: &Harness, args: ResolveArgs, json: bool) -> Result<()> {
    let registry = registry(h);
    let required = parse_capabilities(&args.require)?;
    let task_kind = match (&args.kind, &args.task) {
        (Some(kind), _) => Some(kind.clone()),
        (None, Some(task)) => task_kind_from_tags(h, &registry, task)?,
        (None, None) => None,
    };
    if let Some(task) = &args.task
        && h.snapshot_full()?.tasks.by_id(task).is_none()
    {
        return Err(HarnessError::Usage(format!("unknown task {task}")));
    }
    let request = RouteRequest {
        task_kind,
        classification_hint: args.hint,
        required: required.into_iter().collect::<BTreeSet<_>>(),
        data_classification: args
            .data
            .map(DataClassification::from)
            .unwrap_or(registry.routing().default_data_classification),
        context_tokens: args.context_tokens,
        output_tokens: args.output_tokens,
        explicit_agent: args.agent,
        performance: execution::performance(h)?,
    };
    let decision = resolve(&registry, &request);
    if json {
        crate::cli::print_json(&decision)
    } else {
        print_decision(&decision);
        Ok(())
    }
}

/// Deterministic task classification: the first requirement tag that names a
/// routing rule (tags are ordered) is used as the task kind.
fn task_kind_from_tags(
    h: &Harness,
    registry: &AgentRegistry,
    task_id: &str,
) -> Result<Option<String>> {
    let snapshot = h.snapshot_full()?;
    let task = snapshot
        .tasks
        .by_id(task_id)
        .ok_or_else(|| HarnessError::Usage(format!("unknown task {task_id}")))?;
    let requirements = h.requirements()?;
    let requirement = requirements
        .by_id(&task.requirement)
        .ok_or_else(|| HarnessError::Config(format!("unknown requirement {}", task.requirement)))?;
    Ok(requirement
        .tags
        .iter()
        .find(|tag| registry.routing().rules.contains_key(tag.as_str()))
        .cloned())
}

pub(super) fn status(h: &Harness, execution: Option<&str>, json: bool) -> Result<()> {
    if let Some(id) = execution {
        let (record, cancellation_requested) = execution::load(h, id)?;
        if json {
            crate::cli::print_json(&serde_json::json!({
                "execution": record,
                "cancellation_requested": cancellation_requested,
            }))
        } else {
            println!(
                "{} {} agent={} model={} task={} started={} deadline={} cancellation_requested={}",
                record.id,
                record.status.as_str(),
                record.agent,
                record.model,
                record.task.as_deref().unwrap_or("-"),
                record.started_at,
                record.deadline,
                cancellation_requested
            );
            if let Some(message) = &record.message {
                println!("  {message}");
            }
            Ok(())
        }
    } else {
        let records = execution::list(h)?;
        if json {
            crate::cli::print_json(&records)
        } else {
            for record in records {
                println!(
                    "{} {} agent={} model={} task={} exit={:?} events={} usage={:?}",
                    record.id,
                    record.status.as_str(),
                    record.agent,
                    record.model,
                    record.task.as_deref().unwrap_or("-"),
                    record.exit_code,
                    record.event_count,
                    record.usage
                );
            }
            Ok(())
        }
    }
}

#[derive(Serialize)]
struct WorkflowRow {
    stage: String,
    depends_on: Vec<String>,
    requested_agent: Option<String>,
    resolved_agent: Option<String>,
    routing_reasons: Vec<String>,
}

pub(super) fn workflow(h: &Harness, name: &str, json: bool) -> Result<()> {
    let registry = registry(h);
    let stages = execution::workflow_order(&registry, name)?;
    let performance = execution::performance(h)?;
    let mut rows = Vec::new();
    for stage in stages {
        let request = RouteRequest {
            explicit_agent: stage.agent.clone(),
            required: stage.required_capabilities.iter().copied().collect(),
            data_classification: registry.routing().default_data_classification,
            performance: performance.clone(),
            ..RouteRequest::default()
        };
        let decision = resolve(&registry, &request);
        let mut reasons: Vec<String> = decision
            .candidates
            .iter()
            .flat_map(|candidate| candidate.reasons.iter())
            .chain(decision.notes.iter())
            .filter_map(|reason| serde_json::to_value(reason.code).ok())
            .filter_map(|value| value.as_str().map(str::to_owned))
            .collect();
        reasons.sort();
        reasons.dedup();
        rows.push(WorkflowRow {
            stage: stage.name,
            depends_on: stage.depends_on,
            requested_agent: stage.agent,
            resolved_agent: decision.selected.map(|agent| agent.to_string()),
            routing_reasons: reasons,
        });
    }
    if json {
        crate::cli::print_json(&rows)
    } else {
        for row in rows {
            println!(
                "{} <- [{}] requested={} resolved={} reasons=[{}]",
                row.stage,
                row.depends_on.join(", "),
                row.requested_agent.as_deref().unwrap_or("-"),
                row.resolved_agent.as_deref().unwrap_or("none"),
                row.routing_reasons.join(", ")
            );
        }
        Ok(())
    }
}
