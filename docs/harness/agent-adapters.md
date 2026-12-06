# Agent adapters

The harness core is portable and LLM-free. Agent integration is limited to
entrypoints and documented capabilities.

| Agent | Entrypoint | Resume | Delegation |
|---|---|---|---|
| Codex | `AGENTS.md` | `just harness-resume` | native subagents where available |
| OpenCode | `AGENTS.md` | `just harness-resume` | subagent tool where available |
| Human / CI | none | `just harness-resume` | sequential |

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
