# Evidence

Evidence is the only accepted proof of verification. It lives in
`.harness/evidence/<task>/<id>.json` and is immutable.

```json
{
  "schema": 1,
  "id": "EV-20261205T224501Z-test",
  "requirement": "DB-002",
  "task": "T-DB-002",
  "gate": "test",
  "level": "integration",
  "command": ["cargo", "nextest", "run", "-p", "axvora-db"],
  "exit_code": 0,
  "status": "PASS",
  "started_at": "2026-12-05T22:45:01Z",
  "finished_at": "2026-12-05T22:46:10Z",
  "duration_ms": 69000,
  "tool_versions": { "cargo": "cargo 1.100.1" },
  "fingerprint": {
    "revision": "…",
    "files": { "crates/axvora-db/src/lib.rs": "sha256…" },
    "digest": "sha256…"
  },
  "summary": { "tests_run": 42, "tests_passed": 42, "skipped": 0 },
  "limitations": ["Requires a server URL."],
  "output_tail": "…"
}
```

## Freshness

The fingerprint covers:

- the requirement's `implementation` paths,
- `Cargo.toml` and `Cargo.lock`,
- the requirement's own definition (acceptance criteria, gates, priority, dependencies),
- the definitions of the gates it requires.

It deliberately excludes unrelated requirements, unrelated gates, and mutable
`.harness/` state so that editing one requirement never invalidates another
requirement's evidence. If any covered file changes, the digest changes and
prior evidence is stale. `verify` only counts fresh records, and `sync` reopens a
verified task whose evidence no longer matches.

## Levels

`compile` < `unit` < `integration` < `real_provider` < `production`.

A requirement with `required_level = "real_provider"` cannot be verified by
in-memory or compile-only evidence.

## What is not evidence

- An agent's claim that tests passed.
- Skipped or ignored tests.
- In-memory providers standing in for durable production providers.
- Stale records from an earlier revision.
- Placeholder or mock-only implementations (blocked by review).

## Inspecting

```sh
just harness-evidence              # all records
just harness-evidence-task T-DB-002
just harness-evidence-show EV-…
```

## Retention

`just harness-gc` removes expired evidence for verified tasks after
`retention_days`. Historical verification for open tasks is preserved.
