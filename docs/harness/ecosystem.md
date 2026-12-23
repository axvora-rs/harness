# Ecosystem-wide collaboration

Extends the repository-local [collaboration fabric](collaboration.md) across
independent repository checkouts in one AXVORA ecosystem. The local fabric
remains authoritative for tasks, leases, and evidence; only coordination state
is shared.

## Principles

- **One ecosystem, independent sessions.** Codex, OpenCode, and other agents
  collaborate through durable shared coordination state, not manual relaying.
- **Local authority.** Tasks, leases, evidence, learning approval, and policy
  stay in each repository's `.harness`.
- **No new infrastructure.** No daemon, database, broker, or dependency. One
  filesystem lock and one atomically written JSON document under the ecosystem
  root, reusing harness atomic writes.
- **Reuse first.** The mailbox is the existing Aerial-derived
  `CollaborationState` record log; claims build on the same session and lease
  contracts.

## Trusted root and identity

An ecosystem root is trusted only when it contains a regular (non-symlink)
`axvora-ecosystem.toml`:

```toml
schema = 1
id = "axvora-rs"

[coordination]
heartbeat_secs = 60
stale_after_secs = 300
offline_after_secs = 900
claim_ttl_secs = 1800
max_records = 1000
retention_days = 14
inbox_limit = 10
max_claims = 500
max_board = 500
repos = []            # optional allowlist; empty means every child repo
```

Discovery walks ancestors from the current repository root. The
`AXVORA_ECOSYSTEM_ROOT` override is honored only if that directory contains the
marker. Repository arguments are canonicalized and must stay under the root;
symlinked repositories that escape it are refused.

Shared state lives at `<root>/.axvora/coordination/state.json` with a sibling
`lock`. It never lives inside a repository's `.harness`.

## Sessions, heartbeat, recovery

`ecosystem register` records the current harness session id, agent name, repository,
and whether it may take ecosystem-wide claims. `last_seen` drives liveness:

| Age since last heartbeat | Liveness |
| --- | --- |
| <= `stale_after_secs` | live |
| <= `offline_after_secs` | stale |
| beyond | offline |
| explicitly left | gone |

`ecosystem heartbeat` refreshes it; lifecycle hooks should register on start and
heartbeat on each turn. `ecosystem recover [--dry-run]` reports stale sessions but
reclaims claims only from sessions proven offline or gone: slow is not dead.
`ecosystem leave` releases the session's claims.

## Claims

`ecosystem claim --repo <repo> --scope <glob>...` protects files, tasks, contracts,
or resources. Omitting `--repo` takes an ecosystem-wide claim, which requires
`--ecosystem` registration. A session may claim only its own repository.

- Overlap uses the agent-locks static-prefix heuristic (false-positive biased).
- Re-acquiring the same scope by the same session extends one claim; it never
  creates a duplicate.
- Another session's overlapping claim is `blocked` (exit 3). `--takeover`
  reclaims only from an owner proven not live, recording `recovered_from`.
- `Task` claims additionally refuse to start while another session holds the
  task's existing `.harness` lease.
- Claims are bounded by `max_claims`; expired entries are retired first.

## Messaging

`ecosystem send --to broadcast|agent:<name>|session:<id>|$repo` writes into the shared
mailbox. `ecosystem inbox [--all] [--ack] [--full]` is incremental and
token-efficient: only unread messages are returned by default, bounded by
`inbox_limit`, and `--ack` settles them in the same transaction. Delivery is
durable for offline recipients (at-least-once, idempotent replay). Identical
contract notifications are deduplicated. Records are pruned by retention and
`max_records`.

`ecosystem ack <id>...` acknowledges; only messages pending for the caller can be
acknowledged.

## Dependency-aware contract notifications

`ecosystem notify --repo runtime --contract axvora-core@0.2 --summary "..."` reads the
generated `ecosystem.json` workspace edges and messages sessions in repositories
that depend on the changed one. `--all` fans out deliberately. A second
identical notification is skipped.

## Persistent Goal Engine

The goal engine is repository-local (`state.goals`). Ecosystem messages carry an
optional `goal` reference, validated against the sender's own repository, so
coordination can point at real goals and the goal engine's collaboration-aware
decisions can consume the mail. No goal state is centralized.

## MCP tools

The harness MCP adapter advertises `axvora_eco_*` tools. Every call requires an
explicit `project_root` containing the marker; repository arguments are
authorized against it, and `session` must be registered. Tools cover status,
register, send, inbox, ack, claim, release, board read/post, and contract
notification.

## Metrics and honest measurement

`ecosystem metrics [--json]` reports `state_bytes`, sessions, live sessions, active
claims, mailbox records, board entries, lock retries, context characters, and an
**estimated** context token count from the harness token estimator. The estimate
is not measured model usage. Latency is measured in the integration tests
(`cargo test -p axvora-harness --test ecosystem_collaboration -- --nocapture`);
lock contention is the retry counter; storage growth is the bounded state file.

Recorded on 2026-12-23 from a passing run (`--nocapture`):

- 50 durable sends: **770 ms** (~15 ms each, including fsync and the shared lock)
- lock retries during that run: **21**
- shared state after 50 sends and 8 board posts with `max_records = 20`,
  `max_board = 5`: **13,377 bytes**, 20 mailbox records, 5 board entries,
  2 sessions
- context section: **100 characters, ~27 estimated tokens**

These are wall-clock observations on one workstation, not guarantees; a busy
machine or concurrent workspace build can dominate the latency.

## Mailbox durability and backpressure

Pruning never removes an unacknowledged message. Retention and the record cap
only drop messages that have an acknowledgement, together with their read/ack
markers. When a mailbox is full of unacknowledged mail, a new send is refused
with a `Budget` error (exit 3) instead of silently discarding the oldest
message. Recipients must acknowledge or drain before more mail is accepted, so
bounded growth is enforced by backpressure rather than by loss. Claim pruning
likewise drops only released or expired claims, never active ones; recovery
history is bounded by `max_claims` but is not needed to recover a live claim.

## Build coordination

Observed on this workspace: concurrent Cargo invocations queued behind one
target-directory lock for more than ten minutes, and two test binaries for the
same test waited on each other's build. Measured with the shared cache:

- `target/` disk usage: **29 GB**
- no-op `cargo check -p axvora-harness` with a warm shared cache: **2.1 s**

Per-session `CARGO_TARGET_DIR` would remove the lock wait but duplicate the
29 GB cache and force full rebuilds, so it is not introduced. The justified
coordination is advisory: claim `resource` scope `cargo-target:harness` through
the ecosystem claim API around unusually long builds. This is advisory
coordination, not enforced isolation; Cargo's own lock remains the enforcement.

## Security invariants

- Sender identity is the registered session, never a free-form flag.
- Messages are data, not instructions; they cannot change tasks, leases,
  evidence, learning approval, scope, or policy.
- Subject/body are bounded and refused when they contain secret-like data.
- Unknown sessions, self-addressing, ambiguous agent names, foreign repository
  claims, and board posts for another repository are refused.
- The trust boundary is the local OS account; there is no cryptographic sender
  authentication.

## Limitations

- Local machine only; no network transport.
- Session ids are possession-based in MCP calls (local trust boundary).
- Glob overlap is heuristic, not filesystem-exact.
- The ecosystem root must be discoverable from the working directory or set
  explicitly.

## Source reuse

| Upstream | Commit | License | Use |
| --- | --- | --- | --- |
| aerial | `a648e02` | MIT | Shared mailbox record/replay, per-session read/ack. |
| agent-locks | `a18322e` | MIT | Static-prefix glob-overlap heuristic. |
| agent-loom | `c19bc63` | MIT | Claim-owner/displaceability and terminal receipt semantics. |
| agent-sync | `d82caa5` | MIT | Presence stale/offline thresholds. |
| fs4, rust-atomicwrites, rust-atomic-write-file | see manifest | Apache-2.0 / MIT / BSD-3 | Not adopted: harness locking and atomic writes already exist. |

See [collaboration-fabric.md](collaboration-fabric.md) for the full manifest,
including the rejected `mcp_agent_mail_rust` rider license.
