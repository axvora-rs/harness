# Collaboration fabric: upstream reuse manifest

Research for the cross-session collaboration fabric in
`tools/harness/src/collaboration/`. Clones live outside the production
worktree under `axvora-research/upstream/collaboration/`. All revisions below
were inspected at the commit shown (`git rev-parse --short HEAD`); licenses
were read from each repository's own `LICENSE` file, not inferred.

AXVORA is Apache-2.0. A component is adoptable only when its license permits
redistribution under Apache-2.0 terms **and** its dependency footprint is
justified against existing harness infrastructure.

## Decisions

Ecosystem-wide coordination extends this fabric; see
[ecosystem.md](ecosystem.md) for the trusted-root design, claims, presence,
MCP tools, and measurements. The same Aerial mailbox replay is reused at
ecosystem scope rather than introducing a second message store.

| Upstream | Commit | License (verified) | Decision | What was used / why rejected |
| --- | --- | --- | --- | --- |
| [dcdeniz/aerial](https://github.com/dcdeniz/aerial) | `a648e02` | MIT | **Adopted (source)** | Mailbox record model (`message` / `read` / `ack`) and pending replay adapted into `tools/harness/src/model/collaboration.rs` from `src/mailbox.rs`, `src/envelope.rs`, `src/transcript.rs`. Kept: append-only records, idempotent replay, per-session ack, history cursor. Dropped: daemon, Unix socket, UUID ids, wake/watch. |
| [siy/mailbox-mcp](https://github.com/siy/mailbox-mcp) | `64db900` | Apache-2.0 | Contract reference only | MCP mailbox tool surface; harness already owns an MCP adapter (`tools/harness/src/mcp.rs`), so no second server was added. |
| [osteele/agent-loom](https://github.com/osteele/agent-loom) | `c19bc63` | MIT | Contract reference only | Terminal receipt states and claim-owner/displaceability rules from `src/delivery.ts`, `src/claims.ts`, `src/coordination.ts`. No Rust source to reuse; owner liveness is already available from the harness session store. |
| [v2matosevic/agent-coord](https://github.com/v2matosevic/agent-coord) | `0784ef0` | MIT | Contract reference only | Presence store and name-claim semantics (`tier0/lib/presence-store.mjs`, `name-claims.mjs`); non-Rust. |
| [denfry/agent-sync](https://github.com/denfry/agent-sync) | `d82caa5` | MIT | Contract reference only | Presence stale/offline thresholds and lock TTL/gc behavior (`src/agent_sync/db.py`, `locks.py`, `registry.py`); non-Rust. |
| [sztlink/pi-ensemble](https://github.com/sztlink/pi-ensemble) | `f360c8b` | MIT | Contract reference only | Local blackboard/inbox message types, ack and claim actions (`extensions/pi-ensemble.ts`); non-Rust. |
| [luohoa97/agent-locks](https://github.com/luohoa97/agent-locks) | `a18322e` | MIT | Candidate, not adopted | Static-prefix glob-overlap heuristic (`src/lock/globOverlap.ts`) with a false-positive-biased design. The current intent model de-conflicts by task, requirement, and summary similarity, not path scope, so no path-claim code was added. Revisit if file-scope claims are introduced. |
| [steveyegge/beads](https://github.com/steveyegge/beads) | `d021f43` | MIT | Rejected | Dependency-typed issue graph. The harness task graph already models dependencies, readiness, leases, and cycles; a second issue tracker would duplicate it. (Also recorded in `docs/harness/upstream-research.md`.) |
| [Dicklesworthstone/mcp_agent_mail_rust](https://github.com/Dicklesworthstone/mcp_agent_mail_rust) | `5a5ed8a` | **LicenseRef-MIT-Rider** | **Rejected (license)** | The "OpenAI/Anthropic rider" is part of the license conditions: it grants no rights to named restricted parties and restricts disclosure, hosting, benchmarking, evaluation, and dataset/training use. It is not OSI-approved and would force AXVORA's Apache-2.0 downstream distribution to carry a non-standard restriction. No code was copied, forked from history, or superficially rewritten. |
| [al8n/fs4](https://github.com/al8n/fs4) | `461ae34` | Apache-2.0 | Rejected (dependency) | Cross-platform file locking. `Harness::with_exclusive_lock` already implements exclusion with stale-owner detection and an ownership token (`tools/harness/src/store/mod.rs`). Adding a crate would duplicate it. |
| [untitaker/rust-atomicwrites](https://github.com/untitaker/rust-atomicwrites) | `a15afcb` | MIT | Rejected (dependency) | `store::write_atomic` already does temp-file write, fsync, `.bak` backup, rename, and directory fsync. |
| [andreacorbellini/rust-atomic-write-file](https://github.com/andreacorbellini/rust-atomic-write-file) | `e1ee3a5` | BSD-3-Clause | Rejected (dependency) | Same reason as above; BSD-3-Clause is Apache-2.0-compatible but the capability already exists. |

## Attribution requirements for adopted code

Aerial is MIT: Copyright (c) 2026 Aerial contributors. The MIT permission
notice must be retained in redistributed copies or substantial portions of
the software. The adopted file carries the attribution in its module
documentation; a full upstream `LICENSE` copy belongs in the repository's
third-party notices before any release. No other upstream code is currently
adopted, so no other notice is required.

## Security and correctness review of the adopted mailbox

- Messages are untrusted data. They cannot mutate task leases, evidence,
  learning approval, scope, or policy; only the mailbox record list and
  read/ack markers are written.
- Subject and body pass through the learning sanitizer with configured
  bounds; secret-like content is rejected rather than stored.
- Delivery is at-least-once: replay is idempotent per message id and ack is
  per session, so a lost notification never loses the message and a duplicate
  never double-delivers.
- Records are pruned by retention cutoff and a hard cap under the existing
  snapshot journal, so a crashed write is recovered all-or-nothing.
- Recipients must be known agents or sessions (or explicit broadcast);
  a message cannot address an arbitrary path or identity.

## Modifications to adopted Aerial code

- Record identity comes from the harness's monotonic state sequence
  (`MSG-<stamp>-<n>`), not random UUIDs.
- Read and ack markers are per session, and ack is refused unless the message
  is pending for the caller.
- Records are pruned by retention cutoff and a hard cap inside the existing
  snapshot transaction.
- `MailboxRecord::Message` boxes its payload to keep the persisted enum small
  (`clippy::large_enum_variant`).
- The daemon, Unix socket, wake/watch stream, and MCP server were not adopted;
  the harness already provides CLI, MCP, and session storage.

## CLI surface

Wired as `Command::Collab`:

`axvora-harness collab send | inbox | ack | announce | release-intent | status | share | claim | release-task`

## Verification

Recorded after the concurrent implementation stabilized:

- `cargo test -p axvora-harness`: every target passes, including four new
  black-box tests in `tools/harness/tests/collaboration_fabric.rs`:
  directed mail stays private and read/ack is idempotent; broadcast reaches
  peers but not the sender; overlapping work intents are blocked unless
  forced; three concurrent sessions each sending three broadcasts lose no
  message and produce no duplicate ids.
- `cargo clippy -p axvora-harness --all-targets -- -D warnings`: clean.
- `cargo fmt --all -- --check`: clean.
- `cargo check --workspace --all-targets`: passes (only unused workspace-patch
  warnings).

Earlier in the session the workspace transiently failed to compile because a
different concurrently edited module (`context/embedding`) was mid-write; that
module was never modified as part of this work.
