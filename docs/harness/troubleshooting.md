# Troubleshooting

## `could not acquire the harness lock`

Another harness process holds `.harness/.lock`.

- Wait for it to finish.
- If the process crashed, the lock is removed after `stale_lock_secs`, or run
  `just harness-gc`.
- Never delete a fresh lock while a gate is running.

## `requirements disappeared from the registry`

`sync` refused because an approved id was removed. Restore the requirement or
mark it retired while keeping it in `requirements.toml`. This refusal is the
protection against silent scope loss.

## `verification refused`

The task is not in the required state. The workflow is:

`IN_PROGRESS → IMPLEMENTED → REVIEW_REQUIRED → VERIFYING → VERIFIED`

Run `just harness-review-pass` before `just harness-verify`.

## `gates passed but evidence level is below the required …`

The gate's declared level is weaker than the requirement's `required_level`. Add
a stronger gate (for example a real-provider integration test) or correct the
requirement through review. Never lower the requirement just to pass.

## Doctor reports stale evidence

Source files changed after verification. Re-run `just harness-verify` for the
affected task.

## A gate fails because a tool is missing

Install the tool (`cargo-nextest`, `cargo-deny`, `cargo-machete`, `cargo-audit`)
or register a documented exception. A mandatory gate is never skipped silently.

## `no ready task`

- Everything is pending on unverified dependencies: verify a dependency first.
- Everything is blocked: `just harness-status` lists blockers; clear them with
  `just harness-unblock`.
- Everything is done: the session budget may be exhausted; write a handoff.

## State was corrupted

The harness restores `<name>.json.bak` and warns. If no backup is valid, inspect
`.harness/` and restore from version control. Do not hand-edit state while a gate
is running.

## Handoff is stale

`doctor` warns when `handoff.md` is older than `state.json`. Run
`just harness-handoff` before ending the session.
