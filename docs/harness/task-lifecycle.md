# Task lifecycle

## States

`PENDING`, `READY`, `IN_PROGRESS`, `IMPLEMENTED`, `REVIEW_REQUIRED`, `VERIFYING`,
`VERIFIED`, `FAILED`, `BLOCKED`.

## Allowed transitions

| From | To |
|---|---|
| PENDING | READY, BLOCKED |
| READY | IN_PROGRESS, FAILED, BLOCKED |
| IN_PROGRESS | IMPLEMENTED, FAILED, BLOCKED, READY |
| IMPLEMENTED | REVIEW_REQUIRED, FAILED |
| REVIEW_REQUIRED | VERIFYING, FAILED |
| VERIFYING | VERIFIED, FAILED |
| FAILED | READY, PENDING, BLOCKED |
| BLOCKED | READY, PENDING |
| VERIFIED | READY, PENDING (evidence invalidation only) |

Any other transition is refused.

## Readiness

A task is `READY` only when every dependency task is `VERIFIED`. Dependency edges
come from requirement dependencies (`A` depends on `B` → `T-A` depends on `T-B`).
`sync` and `start` promote eligible pending tasks.

## Leases

`start` acquires a lease bound to the session id. A second session cannot take an
in-progress task while the lease is valid. An expired lease is recovered on
`resume`, `doctor`, or the next `start`.

## Attempts and failures

Each start increments the attempt counter. At the budget limit the task becomes
`FAILED` and must be retried explicitly:

```sh
just harness-retry T-DB-003
just harness-retry-reset T-DB-003   # explicit new budget
```

Failures carry a classification: compilation, test, architecture, security,
dependency, infrastructure, permissions, credentials, flaky, resource,
interrupted, review. Classify before retrying; do not repeat an identical failing
action.

## Blockers

```sh
just harness-block T-DB-003 --kind infrastructure --reason "no PostgreSQL server"
just harness-unblock T-DB-003
```

Blocked tasks never block independent work. Open blockers appear in `status`,
`audit`, `handoff`, and `release-check`.

## Closure

A task reaches `VERIFIED` only through `verify` with fresh passing evidence for
every required gate at the required level. A requirement cannot be reported as
complete because an agent claims it.
