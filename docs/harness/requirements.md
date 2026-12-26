# Requirements registry

`.harness/requirements.toml` is the machine-readable record of approved AXVORA
requirements.

```toml
[[requirements]]
id = "DB-POSTGRES-001"
title = "Production PostgreSQL provider"
description = "The provider works against a real server."
priority = "P0"
dependencies = ["DB-CORE-001"]
acceptance = [
  "Connect to a real PostgreSQL instance",
  "Verify transaction commit and rollback",
  "Verify connection recovery",
  "Verify migrations",
]
implementation = ["crates/axvora-db/src"]
docs = ["docs/database/providers.md"]
tags = ["database", "provider"]
capabilities = ["postgresql"]
gates = ["fmt", "check", "clippy", "test", "features"]
required_level = "real_provider"
limitations = ["Requires a server URL."]
baseline = "experimental"
```

## Fields

| Field | Meaning |
|---|---|
| `id` | Stable identifier. Never reused. |
| `priority` | `P0`–`P3`, used for selection and release checks. |
| `dependencies` | Other requirement ids. Cycles are rejected. |
| `acceptance` | Observable criteria the evaluator checks. |
| `implementation` | Paths fingerprinted for evidence freshness. |
| `docs` | Documentation that must stay accurate. |
| `tags` | Drive skill routing. |
| `capabilities` | AXVORA capability ids satisfied by this requirement. Legacy `capability:<id>` tags are read for compatibility. |
| `gates` | Required quality gates for verification. |
| `required_level` | `compile`, `unit`, `integration`, `real_provider`, `production`. |
| `limitations` | Known gaps; copied into evidence. |
| `status` | `active` (default), `deferred`, `retired`. |
| `baseline` | Imported claim from the status document. Context only. |

## Protection rules

- `sync` refuses when a previously known requirement id disappears. To retire a
  requirement, keep it in the file with `status = "retired"` and a reason in
  `limitations`.
- `sync` hashes each requirement. When acceptance criteria, gates, priority, or
  dependencies change, the task's verification is invalidated and the change is
  reported.
- `verify` never lowers `required_level`; only a reviewed registry change can.

## Adding a requirement

1. Append the entry with a new stable id.
2. Add dependencies that already exist.
3. Run `just harness-sync`.
4. Run `just harness-doctor` to validate gates, paths, and docs.

## Reporting

`just harness-audit` derives coverage from the registry, task state, and
evidence. There is no second progress document to update manually.
