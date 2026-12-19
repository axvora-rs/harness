# Harness quickstart

Build and install the CLI from this repository with
`cargo install --path tools/harness`.
From a project root, run `axvora-harness init`. Alternatively, call this
checkout's Justfile from that root with `just --justfile
/path/to/harness/justfile --working-directory . harness-init`. The examples below use those Justfile
recipes; installed CLI equivalents are `axvora-harness <command>`.

## Prerequisites

- Rust toolchain from `rust-toolchain.toml`
- `just`
- Optional tool gates: `cargo-nextest`, `cargo-deny`, `cargo-machete`, `cargo-audit`

## First run

```sh
just harness-init     # create missing documents, never overwrites
just harness-sync     # create tasks from requirements
just harness-status   # counts, coverage, next ready task
just harness-next     # acquire the next ready task
just harness-context  # bounded context for the active task
```

## One task, end to end

```sh
just harness-next
# implement the change and its tests
just harness-check                      # fast gates
just harness-complete                   # IN_PROGRESS -> IMPLEMENTED
just harness-review                     # mechanical review checks
just harness-review-pass                # IMPLEMENTED -> VERIFYING
just harness-verify                     # run required gates, record evidence
just harness-handoff                    # persist the session handoff
```

`harness-verify` marks the task `VERIFIED` only when every required gate has
fresh passing evidence at the required level.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | Success |
| 1 | Gate, evaluation, doctor, or release check failed |
| 2 | Usage or configuration error |
| 3 | Blocked or execution budget exhausted |
| 4 | Verification refused (workflow, stale state, or registry change) |

## Machine-readable output

```sh
just harness-status-json
just harness-audit-json
just harness-doctor-json
```

## Where to look next

- [Configuration](configuration.md)
- [Task lifecycle](task-lifecycle.md)
- [Evidence](evidence.md)
- [Troubleshooting](troubleshooting.md)
