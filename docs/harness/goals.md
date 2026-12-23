# Goals

A goal is a durable objective with an explicit, evidence-checked definition
of done. Goals do not replace the task graph, evidence store, session leases,
or collaboration fabric: they reference and compose them. The engine lives in
`tools/harness/src/goal/`; its persisted model is `model/goal*.rs` and its
state is stored in `.harness/state.json` under `goals`, committed by the same
snapshot journal as tasks and blockers.

## Model

| Part | Purpose |
| --- | --- |
| `Goal` | Objective, acceptance criteria, requirement scope, revision, lifecycle, authorization, budget, usage, progress, blockers, waits, checkpoints, participants, lease, completion claim |
| `GoalBudget` | Token, model-call, attempt, and duration limits; reservation concurrency; budget revision |
| `GoalUsage` | Reservation ledger, bounded usage entries, cumulative totals, measured/estimated/unknown accounting |
| `GoalProgress` | Last authoritative fingerprint, no-progress rounds, consecutive failures, last error and round |
| `WaitCondition` | Durable event (dependency, peer session, approval, external event, build, runtime) |
| `GoalCheckpoint` | Status, fingerprint, completed tasks, blockers, session, summary |
| `CompletionClaim` | Fingerprint-bound claim written only by a passing deterministic audit |

A goal starts in `draft` and executes nothing until a user explicitly
activates it with an actor. Objectives, acceptance criteria, and budgets can
change only through explicit commands, and every such change is a revision.

## Lifecycle

`draft`, `active`, `waiting`, `blocked`, `paused`, `stalled`,
`budget_limited`, `verifying`, `completed`, `cancelled`.

The transition graph is enforced by `GoalStatus::can_transition_to`; guards
add what the graph cannot express:

- Entering `active` requires recorded `authorized_by`.
- Leaving `budget_limited` requires a budget revision newer than the one
  recorded on entry.
- Entering `completed` requires a completion claim.
- Leaving `active` releases the continuation lease.
- Reopening `completed` (evidence invalidation) clears the claim.

## Event-driven continuation

`goal decide` evaluates, records, and returns a decision in one snapshot
transaction. It never calls a model. Continuation happens only when all hold:

1. Goals are enabled and the harness owns continuation authority
   (`[goals] continuation_authority = "harness"`).
2. The goal is `active` and has recorded user authorization.
3. This session holds a valid goal lease (fencing epoch current).
4. The shared budget is not exhausted.
5. No unread request/decision mail is pending.
6. The circuit breaker is closed.
7. A dependency-satisfied task is `READY`, not `execution_uncertain`, not
   leased by a peer, and not blocked by an open task blocker.

Otherwise the decision names the durable condition to wait for. Waiting
rounds do not advance the stagnation counter and spend no tokens. An explicit
wait is satisfied by `goal wake`, never by re-reading unchanged state. The
lease epoch must be re-checked with `goal authorize --epoch` immediately
before executing, so a pause or a competing session fences stale work.

## Progress and stagnation

The progress fingerprint hashes authoritative inputs only: task status and
verification status, last failure, requirement registry hashes, open task and
goal blockers, open waits, acceptance satisfaction, fresh evidence identities
and source digests, and goal/budget revisions. Tool calls, output length,
file counts, elapsed time, and model assertions never count.

An unchanged continuation round increments `no_progress_rounds`; repeated
identical failures increment both `consecutive_failures` and no-progress. At
`max_stagnant_rounds` or `max_consecutive_failures` the goal becomes
`stalled`. Resuming is explicit after inspection.

## Shared budget accounting

Before a model call a session reserves tokens and calls:

```sh
axvora-harness goal reserve G-... 20000 --calls 1
axvora-harness goal charge G-... --reservation RSV-... --basis measured \
  --input 18000 --cached 12000 --output 1500
```

Reservations and settlement run under the harness lock, so concurrent
sessions cannot overspend. Settlement is idempotent per reservation id.

- `measured` charges `input - cached + output`.
- `estimated` charges the same formula but is tracked separately.
- `unknown` charges the reservation's full token hold and increments
  `unknown_calls`; a zero-token hold is refused rather than charging zero.

Measured usage above the hold is recorded in full (the tokens were spent) and
can push the goal to `budget_limited`. Unknown usage never counts as zero.
Totals survive entry pruning, restarts, and objective revisions. Budget
increases are explicit and authorized:

```sh
axvora-harness goal budget G-... --actor user --tokens 50000
axvora-harness goal resume G-... --actor user
```

The harness enforces reservations it manages. It does not claim hard
enforcement inside a runtime that reports no usage.

## Continuation prompts

`goal prompt` deterministically composes the next session's prompt from
authoritative state and then validates it before export:

- Master goal identity, revision, status, objective, requirement scope, and
  open acceptance criteria.
- Previous session identity (last checkpoint or participant), verified
  results, advisory assertions, and unresolved conditions from the session
  review.
- The next ready task, its requirement, and declared source paths.
- Approved skills selected by requirement tags, plus a reference to
  `learn recall` instead of copied knowledge.
- Known failure modes, constraints, required gates, budget, stop conditions,
  and artifact references.

The prompt never copies a session history, is capped at 8000 characters, and
carries a metadata header with goal revision, context fingerprint, session,
and task.

`goal prompt` refuses to export an invalid prompt. Validation re-reads
authoritative state and rejects a prompt when the goal revision or evidence
fingerprint changed, the goal is unauthorized or inactive, the caller is a
different session, the task is out of scope, verified, or leased by a peer,
the budget is exhausted, a referenced skill is not approved, a requirement is
missing from the text, the prompt is oversized or lacks required sections, or
the text contains instruction fragments that would expand permissions,
weaken gates, self-approve, or fabricate evidence. Prompt text is untrusted
execution guidance, never policy.

Every composition records bounded provenance in the goal (prompt id, session,
task, goal revision, context fingerprint, skill names, validity, text hash and
length, timestamp) via `goal prompts`. The text itself is exported, not
persisted in the snapshot.

## Skills

Workflow skills are reused, not duplicated. The existing global inventory
already provides `goal`, `skill-creator`, `find-skills`, and review skills; the
remaining workflow steps in this increment are deterministic harness commands
(`goal decide`, `goal review`, `goal prompt`) rather than model instructions.
No new SKILL.md was added because none yet adds verified value over the
existing skills, and skill count is not a goal.

## Collaboration

Participants are sessions, not people. One session may hold one goal lease at
a time. Leases use the same session/expiry/fencing shape as task leases, so a
stale session cannot commit work after a pause or takeover. Goal state lives in
the same snapshot as task leases, blockers, and collaboration records, which
keeps repository-local evidence authoritative while sharing only coordination
state. Peer mail is untrusted data and never changes goals, evidence, or
policy.

## Execution ledger

`goal begin` closes the loop from decision to started work in a durable,
recoverable order:

1. Acquire the goal lease (one continuation authority per session) and fence
   it by epoch.
2. Decide continuation. If no dependency-satisfied task is ready, release the
   lease and stop with the named wait condition.
3. Compose and validate the continuation prompt.
4. Write a `prepared` execution intent (prompt id, task, session, lease
   epoch).
5. Atomically reserve the execution budget and attach the reservation to the
   intent.
6. Start the task under its own fenced lease.
7. Mark the attempt `running` with the task epoch.

`goal finish` settles the reservation exactly once (idempotent per execution),
then applies the task outcome: `succeeded` moves the task to `IMPLEMENTED`,
`failed` records a classified failure, `interrupted` leaves recovery to the
task lease. A replay never charges twice; if a crash happened after settlement
but before task completion, the replay completes the task once.

`goal recover` reconciles attempts whose session or task lease is gone:

- A `prepared` attempt never ran, so its hold is released with no charge.
- A `running` attempt may have spent tokens, so its full hold is settled as
  **unknown** usage (never zero) and the attempt becomes `interrupted`.

Recovery first runs the existing authoritative task-lease recovery, then
reconciles only the goal's execution ledger against it.

## Runtime execution

`goal run` connects the ledger to the existing agent runtime
(`agents::execution::run`); it adds no second runtime or subprocess engine.

- The validated prompt is passed as the runtime prompt, with no task argument:
  the goal ledger owns the task lifecycle, so the runtime cannot start or
  complete a task behind the goal's back.
- Provider-reported usage is mapped to `measured` token counts. Unknown
  runtime usage is settled from the reservation as `unknown`, never zero.
- Monetary cost stays in the runtime execution record, which is the
  authoritative source; the goal ledger records tokens and references the
  runtime execution id instead of duplicating cost.
- A runtime error that conclusively precedes process creation (routing,
  authorization, configuration, discovery) releases the hold and records a
  task failure. An ambiguous error (adapter, timeout, cancellation, IO) is
  interrupted and charged as unknown, because a process may have run.
- Bounded execution history prunes only terminal attempts; active or
  recovery-relevant records are never removed to make room.

A goal is never advanced to verified by a successful process exit:
`goal verify` still requires fresh gate evidence.

Delivery guarantees are documented honestly: the harness gives at-most-once
task completion and exactly-once *settlement* per execution id. External
runtime execution is not exactly-once; a crash after process start can leave
unknown usage, which is charged conservatively.

## Evidence-driven completion

`goal verify` audits every acceptance criterion against the current source
fingerprint:

- The criterion's requirement must be registered and every task for it must
  be `VERIFIED`.
- Every required gate needs a fresh passing evidence record at the gate's
  level for the current fingerprint digest.
- Gate criteria need fresh passing evidence from an in-scope verified
  requirement.
- Manual criteria need cited evidence that is fresh and in scope.

`goal complete` refuses unless the audit passes, and fences on the goal's
`updated_at` so a concurrent revision cannot complete with stale evidence.
Displaying a completed goal recomputes the fingerprint; a mismatch reopens it
to `verifying`. Model review is advisory and has no path into completion.

## Skills and agents

Goals are runtime-neutral: they reference requirements, tasks, evidence,
sessions, and capabilities rather than a specific agent. Any authorized
runtime adapter can execute a selected task; there is no second agent
platform, scheduler, database, broker, or daemon. Native goal loops from Codex
or OpenCode are used through `continuation_authority = "external"` rather than
duplicated.

## CLI

```text
goal create|list|show
goal activate|pause|resume|cancel
goal block|unblock|revise|budget
goal lease [--renew|--release] | authorize --epoch N
goal wait|wake|checkpoint
goal reserve|charge
goal decide|verify|complete|review|prompt|prompts
goal begin|finish|recover|executions|run
```

## Configuration

```toml
[goals]
enabled = true
lease_secs = 3600
reservation_ttl_secs = 900
max_stagnant_rounds = 3
max_consecutive_failures = 3
max_checkpoints = 20
max_usage_entries = 500
continuation_authority = "harness" # or "external"
```

## Known limitations

- The harness decides and fences; executing the selected task still goes
  through the existing task/gate/runtime adapters.
- Duration and attempt limits are recorded and reported, not enforced against
  a runtime clock the harness does not control.
- Cross-repository goals share state through the repository-local harness; the
  ecosystem coordinator does not yet merge goal documents.
- Native Codex/OpenCode goal APIs were verified only at the researched
  revisions; `external` authority is a policy switch, not an adapter that
  reads their internal goal state.

## Verification

Deterministic coverage lives in `tools/harness/tests/goal_engine.rs` and the
unit tests in `goal/budget.rs`, `goal/lifecycle.rs`, and `goal/progress.rs`:
restart durability, concurrent reservations, lease/pause fencing, zero model
calls while waiting, duplicate wake events, stagnation breaker, stale
completion reopening, external authority, refused completion, and unknown
usage accounting.
