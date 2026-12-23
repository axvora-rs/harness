# Goal engine: upstream reuse and provenance

Research for the persistent goal engine in `tools/harness/src/goal/` and
`tools/harness/src/model/goal*.rs`. Clones live outside the production
worktree under
`axvora-research/upstream/goals/` at the revisions below (`git rev-parse
--short HEAD`). Licenses were read from each repository's own `LICENSE`.

AXVORA Harness is Apache-2.0. A component was adoptable only when its license
permits redistribution under Apache-2.0 terms and its ideas did not duplicate
existing harness infrastructure.

## Inspected revisions

| Upstream | Commit | License (verified) | What was studied | Decision |
| --- | --- | --- | --- | --- |
| [openai/codex](https://github.com/openai/codex) | `7012841` | Apache-2.0 | `codex-rs/ext/goal/` (`accounting.rs`, `runtime.rs`, `api.rs`, `extension.rs`), `codex-rs/state/goals_migrations/`, `codex-rs/protocol` goal types | **Concepts adopted.** Billable-token formula, reservation-before-call, idempotent per-turn accounting, empty-response and execution-failure thresholds, budget-limited disposition, objective bound (4000 chars), lease/fencing mindset. No crate dependency was taken. |
| [anomalyco/opencode](https://github.com/anomalyco/opencode) | `fc932c8c` | MIT | `packages/core/src/plugin/goal.ts`, `packages/schema/src/goal.ts`, compaction integration | Contract reference only (goal state shape, compaction handoff). |
| [prevalentWare/opencode-goal-plugin](https://github.com/prevalentWare/opencode-goal-plugin) | `de4143c` | MIT | `plans/goal-mode-improvements.md`, state/server tests | **Concepts adopted.** No-progress pause heuristic, checkpoints/history, owner-only persistence, idempotent system-prompt injection, budget wrap-up. Non-Rust; no code copied. |
| [frankbria/ralph-claude-code](https://github.com/frankbria/ralph-claude-code) | `89d7c81` | MIT | loop scripts, `tasks/`, bats tests | **Failure modes adopted as requirements.** Unbounded re-execution of the original prompt, context rot, and false progress; the goal engine requires evidence-based progress and bounded attempts. |
| [snarktank/ralph](https://github.com/snarktank/ralph) | `6c53cb0` | MIT | `ralph.sh`, `prd.json`, `progress.txt`, archive-on-branch-change | **Concepts adopted.** Durable run archive and progress log informed checkpoints and the completion fingerprint; the harness reuses its own task graph instead of a second PRD engine. |
| [temporalio/temporal](https://github.com/temporalio/temporal) | `10bd54e` | MIT | durable execution docs and history/replay model | **Concepts adopted.** Durable waits are events in a persisted history, not timers that re-run work; recovery replays committed state. The harness reuses its snapshot journal rather than a workflow server. |

## Attribution

- Codex is Apache-2.0. The measured-token formula
  (`input - cached_input + output`) and the "unknown usage is never zero"
  rule are adapted from `codex-rs/ext/goal/src/accounting.rs`. AXVORA's
  implementation adds a persisted reservation ledger, per-session holds,
  idempotent settlement by reservation id, and retention of cumulative
  totals across entry pruning.
- No verbatim source from opencode, the goal plugin, either Ralph project, or
  Temporal was copied. Ideas and failure-mode lists were used as design input.
- All upstream checkouts remain research-only. No upstream crate was added to
  `tools/harness/Cargo.toml`.

## Documented failure modes addressed

| Failure mode | Source | AXVORA control |
| --- | --- | --- |
| Polling unchanged state | Codex goal continuation; Ralph loop | Pure `decide` names a durable wait; waits are satisfied by events, and decision rounds for waits do not advance stagnation counters. |
| Empty/duplicate continuation turns | Codex empty-response accounting | No round is recorded for stops; repeated unchanged continuation opens the breaker after a bounded count. |
| Budget overspend | Codex budget-limited goal | Shared reservation ledger inside one lock; unknown usage charges its hold; budget-limited goals need an authorized revision to resume. |
| Retrying the original prompt | Ralph loops | Progress fingerprint over tasks, evidence, blockers, waits, criteria, and registry hashes; a task is selected only when dependencies are verified. |
| Competing continuation loops | OpenCode goal plugin / native goal modes | `continuation_authority` is explicit (`harness` or `external`); external authority stops harness continuation, and one session may hold one goal lease. |
| False completion from agent claims | Codex completion audit prompt | Completion requires fresh harness evidence for every criterion and `VERIFIED` tasks; a stale claim is automatically reopened. |
| Lost state on restart/handoff | Temporal replay; Ralph progress log | Goal state is committed in the harness snapshot journal; checkpoints record status, fingerprint, completed tasks, blockers, and session. |

## Not adopted

- Codex's SQLite goal state and turn-level runtime hooks: the harness already
  owns a file-based snapshot journal and session model.
- Temporal's server, workflow workers, and event-history database: durable
  waits and recovery are satisfied by persisted goal state plus the snapshot
  journal, with no daemon or broker.
- Any model-authored completion signal: review remains advisory.
