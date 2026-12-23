# Agent adapters

The default harness core is portable and LLM-free. Native agent execution is
opt-in and does not change deterministic verification policy. The optional
`ollama` or `unsloth` feature provides provider-configurable local decision and
inference clients; the OpenCode adapter is available without another runtime
or crate.

| Agent | Entrypoint | Resume | Delegation |
|---|---|---|---|
| Codex | `AGENTS.md` | `just harness-resume` | native subagents where available |
| OpenCode | `AGENTS.md` and `.opencode/agents` | `OpenCodeRunner` session resume or `just harness-resume` | explicit profile and session only |
| Human / CI | none | `just harness-resume` | sequential |

Runtime discovery, capability-based routing, execution records, and the
`agent` CLI are documented in [agent runtimes](agent-runtime.md). OpenCode is
one adapter behind the provider-neutral `AgentRuntime` contract; inference
providers (Ollama/Unsloth clients) are not agent runtimes.

## Principles

- `AGENTS.md` is the shared standard entrypoint; provider-specific files are not
  required.
- The harness does not invent hooks, event streams, or APIs an agent does not
  support.
- Subagent review is used only when the session actually provides it. A review by
  the implementing agent is recorded as `self`.
- If an agent cannot launch another session, the documented manual command is
  `just harness-resume`.
- Bounded automation is opt-in: a loop is a shell or agent construct the user
  starts, never something the harness starts on its own.
- `OpenCodeRunner` invokes the installed headless CLI with JSON events, an
  explicit provider-prefixed model identifier (`ollama/<model>` or
  `unsloth/<model>`), a statically declared model, a configurable pinned
  loopback endpoint, and an isolated environment. It rejects external
  provider IDs and requires the caller to select the matching local data
  policy (`LocalOllama` or `LocalUnsloth`). Project configuration and plugins are
  disabled; only the selected `.opencode/agents/<name>.md` profile is copied
  into a private, per-run config directory, and its model is overridden with
  the selected local model.
- CLI state and session data are stored below `.harness/opencode`. Prompts and
  outputs have byte limits; runs have a deadline; cancellation and drop kill
  the supervised process group where the host permits it. `wait` borrows the
  process handle so callers can retry `cancel` after `ProcessTreeCleanup`; the
  adapter escalates to `SIGKILL` and confirms the Unix group is empty before
  reporting cleanup success, and also kills and waits for the direct CLI child.
  System-wide configuration and managed macOS preferences are checked before
  launch; uncertainty fails closed. Dropping the handle makes one best-effort
  cleanup attempt. OpenCode free or remote providers remain
  unavailable until pricing, usage conditions, and privacy terms are verified.
- The selected project agent profile is limited to 1 MiB and checked to remain
  inside the project. Review its permissions before execution; the adapter
  does not turn an agent profile into a security boundary.

## Session protocol

1. `just harness-resume` reads the handoff, recovers expired leases, and prints
   the next action.
2. `just harness-next` acquires one task.
3. Work, verify, and `just harness-handoff` before ending.

No state depends on chat history.

## Parallelism

Supported today:

- Concurrent sessions in one working tree are safe: state updates take a file
  lock, tasks have leases, and each task has one owner.
- Independent tasks can be selected separately by starting them explicitly.

Caveat: the `active task` pointer is shared per repository. With two concurrent
sessions, always pass the task id explicitly (`harness verify T-…`) so a command
does not act on the other session's task.

Not orchestrated by the harness:

- Git worktree creation and merge ordering.
- Cross-worktree shared state.

A parallel agent should use a separate worktree only for file isolation and must
not claim shared `.harness` state unless it points at the same repository root.
Sequential execution is the default when tasks share public contracts.
