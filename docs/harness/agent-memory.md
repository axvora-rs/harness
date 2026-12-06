# Persistent Agent Memory & Session Compaction

AXVORA avoids relying on lossy, ephemeral conversation history by persisting structured, verifiable memory records under `.harness/context/memory/`.

## 1. Memory Store Architecture

Stored in `.harness/context/memory/agent_memory.json`:
- **Decisions**: Accepted architectural designs, ADR references, and trade-offs.
- **Verified Facts**: Validated API contracts, feature flag behaviors, and crate locations.
- **Blockers**: Environmental or infrastructure hurdles with explicit remediation requirements.
- **Failure Remediations**: Record of what failed, why it failed, and how it was fixed.
- **Engineering Lessons**: Reusable insights preventing repeated mistakes across sessions.
- **Session Handoffs**: Compacted session summaries.

## 2. Memory Entry Schema

```json
{
  "id": "decision_001_db_tx",
  "scope": "decision",
  "title": "Connection-Bound Transaction Lifecycles",
  "content": "Database transactions in axvora-db are bound to single connection pools and roll back on Drop unless commit() is explicitly awaited.",
  "requirement_id": "DB-001",
  "source_path": "docs/adr/0006-transaction-lifecycle-contract.md",
  "created_at": "2026-12-06T10:00:00Z",
  "verified": true,
  "invalidation_rule": "Superseded only by new ADR"
}
```

## 3. Session Compaction Protocol

When a session ends or context window limits approach:
```sh
just context-compact
```

### What is Preserved:
1. Current objective and assigned task ID.
2. Requirement acceptance criteria.
3. Open blockers and exact failure causes.
4. List of completed tasks during the session.
5. Exact immediate next action.

### What is Discarded:
1. Verbose compilation or lint error tails.
2. Intermediate exploratory bash command outputs.
3. Duplicate source code excerpts.
4. Redundant progress chatter.
