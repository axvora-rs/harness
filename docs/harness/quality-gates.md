# Quality gates

`.harness/quality-gates.toml` defines executable gates.

```toml
[[gates]]
id = "test"
tier = "standard"
description = "Workspace test suite."
command = ["cargo", "nextest", "run", "--workspace"]
level = "unit"
forbid_skips = true
timeout_secs = 1800
```

## Tiers

| Tier | Gates |
|---|---|
| fast | `fmt`, `check` |
| standard | `clippy`, `test`, `doc`, `architecture`, `features` |
| security | `deny`, `audit`, `security-scan`, `host-security-tests` |
| deep | `integration`, `coverage` |
| release | `machete`, `package`, `semver` |

## Execution rules

- Commands run in the repository root with a timeout.
- Nonzero exit is `FAIL`.
- `forbid_skips = true` fails the gate when output reports skipped or ignored
  tests. Skipped tests are not passing tests.
- Captured output is redacted and tailed before storage.
- Requirement `gates` select which gates a task must pass.
- Missing tools fail the gate. A mandatory gate is never silently skipped.

## Scoped gates

Component requirements may use scoped gates (`fmt-harness`, `clippy-harness`,
`test-harness`) so unrelated concurrent work cannot fail verification of a
different component. Scoped evidence is labeled by the gate id and is never
presented as workspace-wide proof. Integration and release requirements still
use the workspace-wide gates.

## Commands

```sh
just harness-check                 # fast tier
just harness-check-standard        # standard tier
just harness-check-security        # security tier
just harness-verify                # required gates for the active task
just harness-verify-dry-run        # print commands without running
just harness-verify-gate fmt       # one gate, evidence recorded
```

## Release gates

`just harness-release-check` assesses verified requirements and blockers.
`just harness-release-check-gates` additionally executes release-tier gates.

## Exceptions

A known baseline failure is registered as a documented, time-limited exception
in the engineering quality system. It is reported as `BLOCKED` or `UNVERIFIED`,
never converted to `PASS`.
