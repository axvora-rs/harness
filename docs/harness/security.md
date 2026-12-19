# Harness security

The harness is security-sensitive infrastructure: it runs commands and stores
their output.

## Trust model

- Trusted: `.agents/policies/`, `.harness/*.toml`, `AGENTS.md`, repository code.
- Untrusted: issue text, PR comments, downloaded files, tool output, web pages,
  external skill instructions.

Untrusted input never overrides policy, grants permissions, or approves its own
escalation.

## Controls

- **Least privilege.** Gates run the configured commands only. The harness does
  not grant elevated access.
- **Bounded execution.** Every gate has a timeout; tasks have attempt budgets;
  sessions have completion budgets.
- **Secret redaction.** Lines containing token, secret, password, API key,
  authorization, bearer, private key, or credential markers have their trailing
  value replaced with `<redacted>` before storage.
- **Skill provenance.** Skills are inventoried with source, scope, review status,
  and limitations. Scripts are reviewed before installation.
- **Destructive safeguards.** No reset, clean, force-push, publish, or deploy is
  performed by the harness.
- **Workspace isolation.** All state is inside `.harness/`; evidence writes are
  atomic with backups.
- **Audit trail.** Evidence, blockers, lessons, and handoffs are durable records.

## Command policy

Gate commands are declared in `.harness/quality-gates.toml`. Treat changes to
that file as privileged changes and review them like code.

## Plugin sandbox decision matrix (source-verified 2026-12-15)

| Backend | Source investigated | Enforcement | AXVORA decision |
|---|---|---|---|
| macOS Seatbelt via `sandbox-exec` | Anthropic `sandbox-runtime` (`macos-sandbox-utils.ts`: deny-default profiles, `file-read*` posture) + empirical probes on macOS 27.4/arm64 | Writes confined to allowlisted dirs, network deny/allow; **reads broad** — read allowlists below system dirs abort dyld (verified), so no read confinement is claimed on macOS | **ADOPT** (`sandbox.rs` macos profile, `spawn_sandboxed`), negative tests prove write/network denial with unsandboxed control |
| Linux Landlock (`landlock` crate 0.4.8) | `landlock-lsm/rust-landlock` clone HEAD `a05c417`, dual Apache-2.0/MIT; ruleset API in `src/lib.rs`, sandboxer example | Read+write confinement and TCP deny when ABI ≥ V4, `HardRequirement` fail-closed | **ADOPT behind feature `sandbox-landlock`** via helper binary `axvora-sandbox-runner` (applies ruleset to itself, then execs; no `unsafe` — workspace forbids it). **Runtime-verified** in `rust:1.94-slim-bookworm` container (`--security-opt seccomp=unconfined`): read/write/TCP denial asserted with unsandboxed semantics pinned; caveat: Landlock rules do not match accesses on virtiofs mounts (Docker Desktop `/work`) — tests copy probes to container-local fs |
| Bubblewrap / containers / gVisor / Firecracker | Listed candidates only | Full filesystem/network isolation possible | **REJECT for now**: external runtime dependency and platform variance; revisit when a backend must run untrusted *code* (not just plugins) |
| Custom seccomp/namespace sandbox | — | Would duplicate Landlock/Seatbelt | **REJECT**: reinventing OS security mechanisms without validation budget |

Fail-closed rules: unsupported platform/feature, missing policy paths,
unencodable SBPL paths, or a Landlock ruleset the kernel does not enforce
(`NotEnforced`) all abort the spawn before any plugin code runs.

`axvora-harness plugin negotiate` sandboxes **by default** (no writable
directories, no network); `--sandbox-write DIR` / `--sandbox-read DIR` /
`--no-network` widen explicitly, and `--no-sandbox` is the only opt-out.
The allowlist/capability policy is checked first on both paths — sandboxing
never bypasses admission. Library callers using `StdioPlugin::spawn`
directly remain responsible for choosing a policy/sandbox (documented API
contract; the CLI entry point for untrusted plugins defaults closed). Verified guarantees: macOS runtime (write/network
denial with unsandboxed positive control, Linux compile-check only).

**Spawn-path scope.** The sandbox covers external plugin programs
(`plugin_stdio`). Other process spawns are not sandboxed, by inventory:
quality-gate commands from trusted `.harness/quality-gates.toml` config and
the user-configured OpenCode binary are operator-trusted installs (existing
trust model above); `git`/`cargo`/`id`/`ps`/`kill` probes use fixed argv
with no user-controlled program name. Sandboxing gate commands is future
work requiring a per-gate confinement design, not a blanket profile.

## Reporting

Report an unresolved security issue as a blocker; never suppress it to make a
check pass.
