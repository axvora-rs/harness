# Collaboration Fabric

The collaboration fabric lets concurrent Harness sessions coordinate on one
AXVORA project without a daemon, cloud service, or second storage system. Its
state lives in `state.json` and is committed through the existing snapshot
journal; task ownership stays with existing leases.

## What it does

- **Communicate:** bounded session-to-session and broadcast messages.
- **Coordinate ownership:** announce work intents before starting, claim tasks
  through existing leases, and release a lease back to the ready queue.
- **Share verified knowledge:** send learning artifact ids only when they are
  `ACTIVE` and visible in the project; content stays behind learning retrieval.
- **Avoid duplication:** overlapping intents block a second session unless it
  explicitly forces after coordinating.
- **Presence:** peer sessions, active tasks, and unread counts are derived from
  the existing session store, not a new presence database.

## Integration

| Existing infrastructure | Use |
| --- | --- |
| Sessions | Identity is the current session; no caller-supplied sender. |
| Tasks and leases | `collab claim` calls `tasks::start`; `collab release-task` calls the new `tasks::release`. |
| Snapshot journal | Collaboration state is a field of `StateFile`, so messages and intents commit atomically with tasks, state, and blockers. |
| Evidence | Messages never write evidence; tests assert evidence and policy files are unchanged. |
| Context | Task context and handoff include a bounded collaboration section. |
| Learning | Knowledge shares reference `ACTIVE` artifacts only; the fabric cannot change approval, scope, or artifact state. |
| Handoff | `write_handoff` releases this session's intents before removing the session. |
| Ecosystem layer | The `ecosystem` module extends the same session/claim/mail model across checkouts under an explicit `axvora-ecosystem.toml` marker. Repository tasks, leases, and evidence remain authoritative in each checkout. |

## Mailbox model

Records are append-only inside the state document, adapted from Aerial's MIT
mailbox:

```text
Message { message }
Read    { id, by }
Ack     { id, by }
```

Replay for one session yields pending messages in send order. `Read` and `Ack`
are per session. Broadcast messages exclude their sender. `inbox --ack` marks
every shown message read and acknowledged in one mutation.

## Intents

An intent is an early-warning claim, not an authority:

```text
INT-...  session  agent  summary  task?  requirement?  created_at  expires_at  released_at?
```

`collab announce` compares the sanitized summary token set with other active
intents (Jaccard similarity, default 60%) and blocks when a peer overlaps, unless
`--force` is used after coordination. Intents expire after `intent_ttl_secs` and
are released on handoff.

## Configuration

`[collaboration]` in `.harness/config.toml`:

| Key | Default | Meaning |
| --- | --- | --- |
| `enabled` | `true` | Enable coordination commands and context hints. |
| `max_records` | `500` | Mailbox record cap after pruning. |
| `max_intents` | `100` | Active/released intent cap. |
| `retention_days` | `14` | Message retention before pruning. |
| `intent_ttl_secs` | `1800` | Intent lifetime. |
| `similarity_threshold_percent` | `60` | Duplicate-intent threshold. |
| `inbox_limit` | `10` | Messages shown per inbox call. |
| `max_body_chars` | `4000` | Message body bound. |
| `presence_stale_secs` | `3600` | Peer presence staleness. |

Pruning drops expired records, then the oldest messages when over the cap. It is
bounded coordination history, not evidence; task and evidence history remain in
their own stores.

## CLI

```sh
axvora-harness collab send --to broadcast --subject kickoff --body "Starting customer module"
axvora-harness collab inbox [--all] [--ack] [--full]
axvora-harness collab ack MSG-...
axvora-harness collab status
axvora-harness collab announce "implement customer CRUD" [--task T-A] [--force]
axvora-harness collab release-intent [INT-...]
axvora-harness collab share --to agent:beta --artifact KB-... [--note "..."]
axvora-harness collab claim T-A
axvora-harness collab release-task T-A
```

Recipients are `broadcast`, `agent:<name>`, `session:<id>`, or a bare agent name.

## Security invariants

- Sender identity is the current harness session. The process agent name comes from session state or the global `--agent` flag; it is asserted locally, not authenticated. The trust boundary is the OS account.
- Recipients must be live sessions or agents; self-address is refused.
- Message subject/body are bounded and refused if they contain secret-like
  material or would be truncated.
- Messages are data, not instructions. Context sections say so explicitly.
- A message cannot change task status, leases, requirements, gates, evidence,
  learning artifacts, approval, or scope. Tests compare those stores before and
  after.
- Knowledge shares are refused unless the artifact is `ACTIVE` and visible to
  the project; only ids and titles travel in the message.
- Acknowledgement requires the message to be pending for the acknowledging
  session.
- Collaboration state is project-local under `.harness/`, so it cannot leak
  across projects.

## Source reuse

Upstream checkouts live in `axvora-research/upstream/collaboration/`. Reused or
adapted, with revisions:

| Project | Revision | License | Use |
| --- | --- | --- | --- |
| aerial | `a648e02842427cc93bded71c072cee9c4cb500e3` | MIT | Mailbox record/replay and per-recipient pending semantics. |
| agent-coord | `0784ef01d12dd273ff120875c730291c0448ff09` | MIT | Coordination model: intents, task board, peer presence, decision broadcast. |
| mailbox-mcp | `64db900421f23fe047e10158611c9ff7b803b562` | Apache-2.0 | Topic/consumer read-tracking concepts. |
| pi-ensemble | `f360c8b77c04bf5fb5cc06f1900610bca7954b62` | MIT | Multi-agent session/role concepts. |

`mcp_agent_mail_rust` was studied but not reused: its MIT license carries an
OpenAI/Anthropic rider, which is not suitable for general downstream reuse here.
See `THIRD_PARTY_NOTICES.md` for attribution text.

## Verification

Integration tests: `collaboration`, `collaboration_security`,
`collaboration_fabric` (including concurrent sessions), `ecosystem_collaboration`
(cross-repository mail, claims, board, goals, MCP), and
`collaboration_bench`. The full workspace matrix (39 test targets, all
features) passes in an isolated target directory; `cargo fmt`, `cargo clippy
--all-targets --all-features -- -D warnings`, `cargo deny check`, `cargo audit`,
`cargo machete`, and the independent `cargo package` build also pass.

## Performance (debug build, synthetic)

Measured with `cargo test --test collaboration_bench -- --nocapture`:

| Measurement | Result |
| --- | --- |
| 100 sends | ~6.3-7.9 s (about 63-79 ms each, dominated by atomic state fsync) |
| Drain 100 messages in ack batches | ~0.84-0.90 s |
| Status query | ~12-19 ms |
| Context section | 174 characters, ~46 tokens |
| `state.json` growth after 100 messages | ~78 KB |
| 15 sends across 3 concurrent sessions | ~1.0-1.3 s |

Read-only identity resolution avoids a session write: the earlier implementation took
~11.6 s for the same 100 sends and ~60 ms for status.

## Limitations

- The fabric is local to one machine and one project checkout.
- There is no cryptographic sender authentication; identity inherits the
  Harness local-OS trust boundary, and `--agent` can assert a different label
  just as approval actor names can.
- Messages are coordination notes, not durable audit evidence.
- Intent similarity is lexical, not semantic; `--force` remains the human
  tiebreaker.
