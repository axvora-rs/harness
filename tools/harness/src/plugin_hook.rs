//! Bounded lifecycle-hook dispatcher shared by coding-agent plugins.
//!
//! Client adapters (OpenCode, Codex) stay thin: they forward the lifecycle
//! event and a small JSON payload, and this module performs deterministic,
//! local-only harness reads. There is no model call, no network access, and no
//! state mutation here. The payload's paths are never trusted: state is read
//! from the project root the hook was launched for, and only display fields
//! such as the tool name are echoed back (bounded and control-stripped).
//!
//! Hooks are advisory context, never a security boundary. Authorization and
//! verification stay in the harness core.

use std::io::Read;
use std::path::Path;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::{HarnessError, Result};
use crate::model::ContinuationAuthority;
use crate::store::Harness;

/// Maximum accepted hook payload (256 KiB).
pub const MAX_INPUT_BYTES: u64 = 256 * 1024;
/// Maximum injected context characters.
pub const MAX_CONTEXT: usize = 4_000;

/// Which client's output contract to emit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Client {
    Opencode,
    Codex,
}

/// Supported lifecycle events.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    SessionStart,
    UserPromptSubmit,
    PreToolUse,
    PostToolUse,
    PreCompact,
    PostCompact,
    SubagentStart,
    SubagentStop,
    Stop,
    SessionEnd,
    Interrupt,
}

impl Event {
    /// Stable client-facing name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SessionStart => "SessionStart",
            Self::UserPromptSubmit => "UserPromptSubmit",
            Self::PreToolUse => "PreToolUse",
            Self::PostToolUse => "PostToolUse",
            Self::PreCompact => "PreCompact",
            Self::PostCompact => "PostCompact",
            Self::SubagentStart => "SubagentStart",
            Self::SubagentStop => "SubagentStop",
            Self::Stop => "Stop",
            Self::SessionEnd => "SessionEnd",
            Self::Interrupt => "Interrupt",
        }
    }

    /// Codex events whose output parser accepts `additionalContext`
    /// (Codex 0.179.0: PreToolUse, PostToolUse, SessionStart,
    /// UserPromptSubmit, SubagentStart).
    const fn codex_accepts_context(self) -> bool {
        matches!(
            self,
            Self::SessionStart
                | Self::UserPromptSubmit
                | Self::PreToolUse
                | Self::PostToolUse
                | Self::SubagentStart
        )
    }
}

/// The bounded subset of a client hook payload this dispatcher uses.
#[derive(Default, Deserialize)]
struct HookInput {
    #[serde(default, alias = "sessionID")]
    session_id: Option<String>,
    #[serde(default)]
    tool_name: Option<String>,
}

/// Run one hook event: read stdin, emit the client's bounded JSON response.
pub fn run(root: &Path, client: Client, event: Event) -> Result<()> {
    let input = read_input()?;
    let context = match Harness::open(root) {
        Ok(h) => context(&h, event).unwrap_or(None),
        Err(_) => None,
    };
    println!("{}", response(client, event, context.as_deref(), &input));
    Ok(())
}

fn read_input() -> Result<HookInput> {
    let mut raw = Vec::new();
    std::io::stdin()
        .lock()
        .take(MAX_INPUT_BYTES + 1)
        .read_to_end(&mut raw)
        .map_err(|error| HarnessError::State(format!("hook input read failed: {error}")))?;
    if raw.len() as u64 > MAX_INPUT_BYTES {
        return Ok(HookInput::default());
    }
    Ok(serde_json::from_slice(&raw).unwrap_or_default())
}

fn response(client: Client, event: Event, context: Option<&str>, input: &HookInput) -> Value {
    let context = context.filter(|text| !text.is_empty());
    match client {
        Client::Opencode => json!({
            "event": event.as_str(),
            "session_id": input.session_id.as_deref().map(clean),
            "tool": input.tool_name.as_deref().map(clean),
            "context": context,
        }),
        Client::Codex if event.codex_accepts_context() => match context {
            Some(text) => json!({
                "hookSpecificOutput": {
                    "hookEventName": event.as_str(),
                    "additionalContext": text,
                }
            }),
            None => json!({}),
        },
        Client::Codex => json!({}),
    }
}

/// Deterministic context for one event. `None` means "inject nothing".
fn context(h: &Harness, event: Event) -> Result<Option<String>> {
    match event {
        Event::SessionStart | Event::UserPromptSubmit => session_context(h),
        Event::PreCompact | Event::PostCompact => compaction_context(h),
        Event::Stop => stop_context(h),
        Event::PreToolUse
        | Event::PostToolUse
        | Event::SubagentStart
        | Event::SubagentStop
        | Event::SessionEnd
        | Event::Interrupt => Ok(None),
    }
}

fn session_context(h: &Harness) -> Result<Option<String>> {
    let goals = crate::goal::list(h, false)?;
    if goals.is_empty() {
        return Ok(Some(format!(
            "[axvora] workspace `{}` is initialized; no active goal.",
            h.config.project
        )));
    }
    let session = current_session(h)?;
    let snapshot = h.snapshot_full()?;
    let mut text = format!(
        "[axvora] workspace `{}`; {} active goal(s).",
        h.config.project,
        goals.len()
    );
    for goal in goals.iter().take(3) {
        text.push_str(&format!(
            "\n- {} [{}] {}",
            summary_id(&goal.id),
            goal.status.as_str(),
            truncate(&goal.title, 120)
        ));
        if let Some(task) = crate::goal::ready_task(&snapshot, goal, &session) {
            text.push_str(&format!(
                "\n  next: {} [{}] {}",
                summary_id(&task.id),
                task.status.as_str(),
                truncate(&task.title, 120)
            ));
        }
    }
    Ok(Some(truncate(&text, MAX_CONTEXT)))
}

fn compaction_context(h: &Harness) -> Result<Option<String>> {
    let goals = crate::goal::list(h, false)?;
    let handoff = crate::handoff::render(h, &[])?;
    let mut text = String::from("[axvora] preserve across compaction:");
    for goal in goals.iter().take(3) {
        text.push_str(&format!(
            "\n- {} [{}] {}",
            summary_id(&goal.id),
            goal.status.as_str(),
            truncate(&goal.objective, 160)
        ));
    }
    text.push_str("\n- handoff:\n");
    text.push_str(&truncate(&handoff, 1_500));
    Ok(Some(truncate(&text, MAX_CONTEXT)))
}

fn stop_context(h: &Harness) -> Result<Option<String>> {
    let goals = crate::goal::list(h, false)?;
    let Some(goal) = goals.first() else {
        return Ok(None);
    };
    let session = current_session(h)?;
    let snapshot = h.snapshot_full()?;
    let next = crate::goal::ready_task(&snapshot, goal, &session)
        .map(|task| {
            format!(
                "{} [{}] {}",
                summary_id(&task.id),
                task.status.as_str(),
                truncate(&task.title, 120)
            )
        })
        .unwrap_or_else(|| "no ready task".to_owned());
    let authority = h.config_file.goals.continuation_authority;
    let authority_note = match authority {
        ContinuationAuthority::External => {
            "continuation authority: external (the native runtime owns the loop)"
        }
        ContinuationAuthority::Harness => {
            "continuation authority: harness (continue only through axvora-harness goal)"
        }
    };
    Ok(Some(truncate(
        &format!(
            "[axvora] {} [{}] {}; next: {next}; {authority_note}.",
            summary_id(&goal.id),
            goal.status.as_str(),
            truncate(&goal.title, 120)
        ),
        MAX_CONTEXT,
    )))
}

fn current_session(h: &Harness) -> Result<String> {
    Ok(h.current_identity()?
        .map(|(session, _)| session)
        .unwrap_or_default())
}

fn summary_id(id: &str) -> String {
    truncate(id, 40)
}

fn clean(value: &str) -> String {
    truncate(value, 120)
}

/// Strip control characters and cap length.
pub fn truncate(value: &str, max: usize) -> String {
    let mut chars = value.chars();
    let mut out: String = chars
        .by_ref()
        .take(max)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if chars.next().is_some() {
        out.push_str("...");
    }
    out
}
