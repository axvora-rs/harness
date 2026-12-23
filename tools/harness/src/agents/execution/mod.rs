//! Bounded agent execution integrated with existing leases, locks, and records.
//!
//! An execution record is operational history, never verification evidence:
//! nothing here transitions a task to `VERIFIED`.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::ErrorKind,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::{
    error::{HarnessError, Result},
    model::DataClassification,
    store::{Harness, compact_now, now_rfc3339, parse_timestamp, write_atomic},
};

use super::{
    descriptor::InventorySource, ids::AgentId, registry::AgentRegistry, routing::AgentPerformance,
    runtime::Usage,
};

/// On-disk schema for execution records.
pub const EXECUTION_SCHEMA: u32 = 1;
const MAX_MESSAGE_BYTES: usize = 512;
static NEXT_EXECUTION: AtomicU64 = AtomicU64::new(0);

/// Lifecycle of one recorded execution.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionStatus {
    Running,
    Succeeded,
    Failed,
    Cancelled,
    TimedOut,
    Interrupted,
}

impl ExecutionStatus {
    pub const fn is_active(self) -> bool {
        matches!(self, Self::Running)
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::TimedOut => "timed_out",
            Self::Interrupted => "interrupted",
        }
    }
}

/// Durable record of one agent execution.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ExecutionRecord {
    pub schema: u32,
    pub id: String,
    pub agent: String,
    pub runtime: String,
    pub model: String,
    pub provider: String,
    pub external: bool,
    pub data_classification: DataClassification,
    pub task: Option<String>,
    pub session: String,
    pub status: ExecutionStatus,
    pub started_at: String,
    pub updated_at: String,
    pub deadline: String,
    pub exit_code: Option<i32>,
    pub event_count: usize,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    pub usage: Usage,
    pub message: Option<String>,
}

/// Directory holding execution records and cancellation markers.
pub fn executions_dir(h: &Harness) -> PathBuf {
    h.harness_dir().join("agents").join("executions")
}

fn ensure_dir(h: &Harness) -> Result<PathBuf> {
    let directory = executions_dir(h);
    fs::create_dir_all(&directory)?;
    Ok(directory)
}

fn valid_record_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn record_path(h: &Harness, id: &str) -> Result<PathBuf> {
    if !valid_record_id(id) {
        return Err(HarnessError::Usage("invalid execution id".to_owned()));
    }
    Ok(executions_dir(h).join(format!("{id}.json")))
}

fn cancel_marker(h: &Harness, id: &str) -> Result<PathBuf> {
    if !valid_record_id(id) {
        return Err(HarnessError::Usage("invalid execution id".to_owned()));
    }
    Ok(executions_dir(h).join(format!("{id}.cancel")))
}

fn read_all(h: &Harness) -> Result<Vec<ExecutionRecord>> {
    let directory = executions_dir(h);
    let entries = match fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut records = Vec::new();
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
            continue;
        }
        let bytes = fs::read(&path)?;
        let record: ExecutionRecord = serde_json::from_slice(&bytes).map_err(|error| {
            HarnessError::State(format!(
                "execution record {} is invalid: {error}",
                path.display()
            ))
        })?;
        records.push(record);
    }
    records.sort_by(|left, right| {
        left.started_at
            .cmp(&right.started_at)
            .then_with(|| left.id.cmp(&right.id))
    });
    Ok(records)
}

fn save_unlocked(h: &Harness, record: &ExecutionRecord) -> Result<()> {
    ensure_dir(h)?;
    let path = record_path(h, &record.id)?;
    write_atomic(&path, &serde_json::to_vec_pretty(record)?)
}

fn expired(deadline: &str) -> bool {
    parse_timestamp(deadline).is_some_and(|deadline| deadline <= Timestamp::now())
}

fn sweep(records: &mut [ExecutionRecord], h: &Harness) -> Result<()> {
    for record in records.iter_mut() {
        if record.status.is_active() && expired(&record.deadline) {
            record.status = ExecutionStatus::Interrupted;
            record.updated_at = now_rfc3339();
            record.message =
                Some("recorded deadline passed without a completion update".to_owned());
            save_unlocked(h, record)?;
        }
    }
    Ok(())
}

/// List records, marking expired running records as interrupted.
pub fn list(h: &Harness) -> Result<Vec<ExecutionRecord>> {
    h.with_exclusive_lock(|| {
        let mut records = read_all(h)?;
        sweep(&mut records, h)?;
        Ok(records)
    })
}

/// Load one record and whether its cancellation was requested.
pub fn load(h: &Harness, id: &str) -> Result<(ExecutionRecord, bool)> {
    let path = record_path(h, id)?;
    let bytes = fs::read(&path)
        .map_err(|error| HarnessError::Usage(format!("execution {id} is unavailable: {error}")))?;
    let record: ExecutionRecord = serde_json::from_slice(&bytes)?;
    let marker = cancel_marker(h, id)?.exists();
    Ok((record, marker))
}

fn create_running(h: &Harness, record: &ExecutionRecord, limit: u32) -> Result<()> {
    h.with_exclusive_lock(|| {
        let mut records = read_all(h)?;
        sweep(&mut records, h)?;
        let active = records
            .iter()
            .filter(|record| record.status.is_active())
            .count();
        if limit == 0 || active as u32 >= limit {
            return Err(HarnessError::Budget(format!(
                "concurrent agent execution limit reached ({limit})"
            )));
        }
        if records.iter().any(|existing| existing.id == record.id) {
            return Err(HarnessError::State(
                "execution id already exists".to_owned(),
            ));
        }
        save_unlocked(h, record)
    })
}

/// Request cooperative cancellation of a running execution.
pub fn request_cancel(h: &Harness, id: &str) -> Result<()> {
    h.with_exclusive_lock(|| {
        let path = record_path(h, id)?;
        let bytes = fs::read(&path).map_err(|error| {
            HarnessError::Usage(format!("execution {id} is unavailable: {error}"))
        })?;
        let mut record: ExecutionRecord = serde_json::from_slice(&bytes)?;
        if record.status.is_active() && expired(&record.deadline) {
            record.status = ExecutionStatus::Interrupted;
            record.updated_at = now_rfc3339();
            record.message =
                Some("recorded deadline passed without a completion update".to_owned());
            save_unlocked(h, &record)?;
        }
        if !record.status.is_active() {
            return Err(HarnessError::Refused(format!(
                "execution {id} is {}; nothing to cancel",
                record.status.as_str()
            )));
        }
        ensure_dir(h)?;
        write_atomic(&cancel_marker(h, id)?, b"cancel\n")
    })
}

fn cancel_requested(h: &Harness, id: &str) -> bool {
    cancel_marker(h, id).is_ok_and(|path| path.exists())
}

fn finish(h: &Harness, mut record: ExecutionRecord) -> Result<()> {
    record.updated_at = now_rfc3339();
    h.with_exclusive_lock(|| {
        save_unlocked(h, &record)?;
        if let Ok(marker) = cancel_marker(h, &record.id) {
            let _ = fs::remove_file(marker);
        }
        Ok(())
    })
}

fn new_id() -> String {
    format!(
        "E-{}-{}-{}",
        compact_now(),
        std::process::id(),
        NEXT_EXECUTION.fetch_add(1, Ordering::Relaxed)
    )
}

/// Aggregate measured performance from completed execution records.
///
/// Cancellations and interrupted runs are excluded from the denominator: they
/// say nothing about agent quality. Unknown samples stay unknown.
pub fn performance(h: &Harness) -> Result<BTreeMap<String, AgentPerformance>> {
    let mut totals: BTreeMap<String, (u64, u64, u64, u64)> = BTreeMap::new();
    for record in list(h)? {
        let counted = match record.status {
            ExecutionStatus::Succeeded => Some(true),
            ExecutionStatus::Failed | ExecutionStatus::TimedOut => Some(false),
            ExecutionStatus::Running
            | ExecutionStatus::Cancelled
            | ExecutionStatus::Interrupted => None,
        };
        let Some(succeeded) = counted else {
            continue;
        };
        let entry = totals.entry(record.agent.clone()).or_default();
        entry.0 = entry.0.saturating_add(1);
        if succeeded {
            entry.1 = entry.1.saturating_add(1);
        }
        if let Some(duration) = record.duration_ms {
            entry.2 = entry.2.saturating_add(duration);
            entry.3 = entry.3.saturating_add(1);
        }
    }
    Ok(totals
        .into_iter()
        .map(
            |(agent, (attempts, successes, duration_sum, duration_count))| {
                (
                    agent,
                    AgentPerformance {
                        attempts,
                        successes,
                        average_duration_ms: (duration_count > 0)
                            .then(|| duration_sum / duration_count),
                    },
                )
            },
        )
        .collect())
}

/// Resolve a workflow's stages into a deterministic execution order.
///
/// This does not add a scheduler: stages are ordered by their declared
/// dependencies and each stage runs through the existing task/agent path.
pub fn workflow_order(
    registry: &AgentRegistry,
    name: &str,
) -> Result<Vec<crate::model::WorkflowStage>> {
    let workflow = registry
        .workflow(name)
        .ok_or_else(|| HarnessError::Usage(format!("unknown workflow {name}")))?;
    let mut remaining: Vec<_> = workflow.stages.clone();
    let mut ordered = Vec::new();
    let mut done = BTreeSet::new();
    while !remaining.is_empty() {
        let mut ready: Vec<_> = remaining
            .iter()
            .filter(|stage| {
                stage
                    .depends_on
                    .iter()
                    .all(|dependency| done.contains(dependency))
            })
            .cloned()
            .collect();
        if ready.is_empty() {
            return Err(HarnessError::Config(format!(
                "workflow {name} has an unresolved dependency cycle"
            )));
        }
        ready.sort_by(|left, right| left.name.cmp(&right.name));
        for stage in ready {
            done.insert(stage.name.clone());
            remaining.retain(|candidate| candidate.name != stage.name);
            ordered.push(stage);
        }
    }
    Ok(ordered)
}

/// Whether an agent entry is configured (not merely discovered).
pub fn is_configured(registry: &AgentRegistry, agent: &AgentId) -> bool {
    registry
        .agent(agent)
        .is_some_and(|entry| entry.source == InventorySource::Configured)
}

fn runtime_to_harness(error: super::runtime::RuntimeError) -> HarnessError {
    HarnessError::State(format!("agent runtime: {error}"))
}

mod run;

pub use run::{RunOptions, RunReport, run};
