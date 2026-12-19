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

## Transaction guarantees (verified)

- **Atomicity**: `mutate` commits via a write-ahead snapshot journal
  (`snapshot-journal.json`, file-synced + directory-synced on Unix).
  A crash before the journal lands keeps the old snapshot; a crash
  after it replays the journal idempotently on next open. A corrupt
  journal fails closed with a `State` error and live files untouched
  (test: `corrupt_journal_fails_closed_and_preserves_live_files`).
- **Lock ownership**: release removes the lock file only if its token
  still matches ours; a stale-steal by another owner is never deleted
  (test: `lock_release_never_removes_a_foreign_owner_lock`).
- **Concurrency**: concurrent `mutate` calls from multiple processes/
  threads serialize on the file lock with no lost updates
  (test: `concurrent_mutations_are_serialized_without_loss`, 4×5).
- **Limits**: durability against power loss relies on filesystem
  rename+fsync semantics (Unix directory fsync; other platforms rely
  on OS rename atomicity only). Process-crash (not power-loss)
  recovery is fully tested; power-loss behavior is NOT VERIFIED.

## Lease fencing, heartbeat, uncertain outcomes (verified)

- **Fencing epochs**: every lease acquisition (fresh or takeover) increments
  the task's monotonic `lease_counter`; the lease carries it as `epoch`.
  `tasks::start` returns the epoch, `task heartbeat` renews expiry and
  returns it. A worker whose lease expired or was taken over is refused
  by heartbeat and by `complete` (`resolve_active` ownership check).
- **Verify fence**: gates run outside the lock; the commit re-validates
  (status, owner, updated_at) captured at start. A concurrent change
  aborts the commit with `Refused` — evidence stays recorded, state does
  not advance (test: `verify_commit_is_fenced_against_concurrent_change`).
- **Uncertain recovery**: expiry-recovery of an IN_PROGRESS task marks
  `execution_uncertain`. Auto-scheduling (`next_ready`) never picks such
  tasks; only an explicit `task start <id>` (acknowledgement note) or
  `task retry` clears the flag. Unknown side effects are never blindly
  retried by automation.
- **Crash recovery**: a SIGKILLed worker can leave lock/journal behind.
  Next opener recovers the journal idempotently; the stale lock is
  stolen only when its age exceeds `stale_lock_secs` *and* the owner pid
  is dead (same host) — before that, callers get an explicit
  `LockTimeout`, never corruption (tests:
  `process_kill_mid_commit_recovers_consistent_state`,
  `stale_lock_recovery_keeps_a_live_local_owner`).
- **Not covered**: multi-host lock stealing (foreign-host locks are
  treated stale only after the age threshold), power-loss durability
  beyond rename+fsync semantics, and lease clocks across skewed hosts.
- **Multi-process**: two independent worker processes mutating one root
  serialize on the file lock; after one is SIGKILLed mid-loop the survivor
  steals the stale lock (dead pid + age), replays any journal, and
  completes its full mutation budget with no lost updates (test:
  `multi_process_recovery_survivor_loses_no_updates`).
- **Load flake (root-caused 2026-12-16)**: under full CPU load the
  multi-process test's survivor worker previously died at startup:
  `ensure_session` single-attempt hit the 2 s lock timeout against the
  competing worker and the child exited before writing its marker.
  Test workers now retry session acquisition and mutations; 4/4
  full-suite runs under 6-way CPU load pass. (Product behavior is
  unchanged: interactive CLI callers still see an explicit
  `LockTimeout` under contention.)
