# Recovery

Every session can be interrupted. State is designed to survive it.

## Durable documents

| File | Purpose |
|---|---|
| `tasks.json` | task graph, status, leases, attempts |
| `state.json` | session, active task, registry snapshot, revision |
| `blockers.json` | open and cleared blockers |
| `handoff.md` | exact next action and session notes |
| `evidence/` | immutable verification records |

Writes acquire `.harness/.lock`, write a temporary file, fsync, keep the previous
version as `.bak`, and rename atomically.

## Corrupted state

If a JSON document cannot be parsed, the harness restores `<name>.json.bak` and
prints a warning. If no valid backup exists, the command fails with a state error
instead of guessing.

## Interrupted task

An expired lease is recovered by `resume`, `doctor`, or the next `start`:

- the task returns to `READY` (or `FAILED` when attempts are exhausted),
- the note `recovered after interrupted session` is appended,
- the active task pointer is cleared.

## Stale lock

A lock older than `stale_lock_secs` is removed automatically by the next
mutation, or by `just harness-gc`.

## Session protocol

```sh
just harness-resume    # recover + read handoff
just harness-next      # continue
just harness-handoff   # persist before stopping
```

Never depend on chat history for recovery.
