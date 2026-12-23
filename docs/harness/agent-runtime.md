# Agent runtimes, discovery, and routing

The harness treats an **agent runtime** as an autonomous executor with
sessions, workspaces, structured events, and process supervision. That is a
different contract from an **inference provider** (Ollama, Unsloth, or any
OpenAI-compatible endpoint), which only answers chat, generation, embedding,
or decision requests. The optional `ollama`/`unsloth` clients remain inference
providers; they are not agent runtimes.

OpenCode is the only supported executable adapter. The boundary exists so it
can be replaced without touching routing or the task engine, not so the harness
can host a runtime ecosystem: there is no plugin runtime loader, no scheduler,
and no runtime marketplace. The execution layer (`axvora_harness::agents`)
never names OpenCode agents, providers, or models in its routing policy.

## Layers

| Layer | Responsibility | Source |
| --- | --- | --- |
| `contracts` | Versioned, provider-neutral capability vocabulary and negotiation | `src/contracts.rs` |
| `runtime` | Minimal executor contract: plan, launch, poll, cancel, usage | `src/agents/runtime.rs` |
| `discovery` | Read-only observation of installed tooling and profiles | `src/agents/discovery.rs` |
| `registry` | Merge inventory with trusted configuration; validate references | `src/agents/registry/` |
| `routing` | Deterministic selection with per-candidate explanations | `src/agents/routing/` |
| `execution` | Records, concurrency, cancellation, task leases | `src/agents/execution.rs` |
| adapter | OpenCode process/event integration | `src/agents/opencode_runtime.rs`, `src/opencode.rs` |

Capability negotiation is the only cross-adapter contract. Unsupported
capabilities are explicit errors (`CapabilityNegotiationError`), never emulated
or silently ignored.

## Discovery is inventory, not authorization

`agent discover` probes configured runtimes and, when no OpenCode-kind runtime
is configured, the installed `opencode` CLI. Probes are bounded subprocesses
with byte-capped output and a deadline:

- `opencode --version` establishes availability and version.
- `opencode models` enumerates `provider/model` lines (verified against
  OpenCode v2.6.7; the command exists without `--standalone`).
- Project agent profiles come from the existing `.opencode/agents/*.md`
  convention that `OpenCodeRunner` already understands.

A discovered model or profile is shown as `discovered` and can never be
selected for execution on its own. Only `[agents]` and `[models]` entries in the
project configuration are eligible. Discovery failure is reported as a warning
and leaves the inventory unobserved rather than guessing.

## Configuration

The existing `.harness/config.toml` is extended; there is no second
configuration system. Every new field is optional, so schema 1 documents
remain valid.

```toml
[execution]
max_concurrent_agents = 1     # 0 refuses every execution

[runtimes.opencode]
kind = "opencode"            # open identifier; only implemented kinds execute
binary = "opencode"
enabled = true
endpoint = "http://127.0.0.1:11434"
local_providers = ["ollama"]  # trusted local provider ids
external_providers = []      # explicit external authorization; empty denies
timeout_secs = 1800
max_output_bytes = 4194304
discover_models = true
discover_agents = true

[models.local-fast]
model = "ollama/qwen3:8b"     # exact runtime id, provider/model
context_tokens = 32768
max_output_tokens = 4096
priority = 5
capabilities = ["structured_events"]

[models.review-fast]
model = "opencode/some-free-model"
context_tokens = 128000
max_output_tokens = 8192
priority = 10

[agents.builder]
runtime = "opencode"
model = "local-fast"          # model alias, never a raw id
profile = "builder"          # runtime-native profile; defaults to the agent id
capabilities = ["structured_events"]
priority = 10
max_data_classification = "internal"
enabled = true

[agents.reviewer]
runtime = "opencode"
model = "review-fast"
priority = 20

[routing]
default_agent = "builder"
max_external_classification = "public"
default_data_classification = "restricted"
allow_fallback = false

[routing.rules.review]
require = ["structured_events"]
prefer = ["reviewer"]
deny = []
min_success_rate = 0.9          # measured from execution records
max_average_duration_ms = 120000

[workflows.change]
description = "Plan, implement, review"
[[workflows.change.stages]]
name = "plan"
agent = "builder"
[[workflows.change.stages]]
name = "review"
agent = "reviewer"
depends_on = ["plan"]
required_capabilities = ["structured_events"]
```

### Precedence and validation

Lowest to highest:

1. adapter defaults,
2. discovered inventory,
3. `[runtimes]`,
4. `[models]`,
5. `[agents]`,
6. explicit CLI flags (`--agent`, `--require`, `--data`, ...).

Explicit configuration always wins over a probe (for example a configured
`binary` replaces the probed path). Unknown model aliases, runtime references,
duplicate stage names, dependency cycles, and a provider declared both local
and external are reported by `agent doctor`. A runtime with a kind that has no
implementation is valid inventory but fails explicitly when execution is
requested. Credentials never belong in this file; external runs reuse the
caller's installed OpenCode provider configuration.

## Deterministic routing

For each candidate agent, `routing` applies the same hard checks:

- agent is configured (not merely discovered), enabled, and has a runtime;
- runtime is enabled and healthy;
- model alias resolves to one exact configured model (no fallback alias);
- provider is authorized by runtime policy (local, external, or denied);
- external providers are refused for confidential or restricted data, and for
  anything above `routing.max_external_classification`;
- agent data ceiling, required capabilities, context capacity, and output
  budget are satisfied;
- external models absent from an observed inventory are refused;
- rule `deny` entries are refused.

Scores are deterministic: agent priority, model priority, rule preference,
explicit request, then default agent. Ties break on the agent id. Every
candidate carries reasons such as `capability_missing`, `external_data_denied`,
`provider_unauthorized`, or `model_not_reported`. When the highest-scored
candidate is rejected and `allow_fallback` is false, the decision selects
nothing and records `fallback_suppressed` instead of silently choosing a lower
agent.

A classification hint can select a rule, but it is advisory: it never removes a
hard check and is recorded as `advisory_classification`. Model output cannot
change provider authorization or data classification.

Optional performance gates (`min_success_rate`, `max_average_duration_ms`) use
only measured execution records: successes over completed attempts and the
average recorded duration. Cancelled and interrupted runs are excluded. With no
samples the candidate is rejected as `performance_unverified`; unknown is never
treated as passing. Metrics add a check, never a bypass.

## Execution

`agent run` resolves a route, validates a plan, then:

- acquires the existing task lease with `harness task start` when `--task` is
  given (another session's live lease is refused);
- uses the task's existing worktree path when one was created;
- assembles the existing bounded task context when no prompt is supplied;
- records a concurrency slot under the harness file lock;
- launches through the runtime adapter and polls until completion, timeout,
  cancellation, or failure.

Records live under `.harness/agents/executions/<id>.json`. Usage is either
`reported` or `unknown`; unknown is never written as zero. `agent cancel <id>`
writes a cooperative marker that the supervising process observes and turns
into process-group termination. An expired running record is marked
`interrupted`. **An execution record is operational history, never verification
evidence**: no agent outcome transitions a task to `VERIFIED`, and the existing
gate/evidence path remains the only route to verification.

## CLI

```sh
axvora-harness agent discover [--runtime opencode] [--json]
axvora-harness agent list [--runtime opencode] [--json]
axvora-harness agent doctor [--json]
axvora-harness agent inspect <agent> [--json]
axvora-harness agent resolve --kind review --data public --require structured_events
axvora-harness agent run --agent builder --prompt "..." --dry-run
axvora-harness agent run --task T-EX-001 --data internal
axvora-harness agent status [<execution>] [--json]
axvora-harness agent cancel <execution>
axvora-harness agent workflow change [--json]
```

`--dry-run` prints the structured arguments with a `<prompt>` placeholder; the
prompt is never echoed. JSON output is available through the global `--json`
flag.

## Security posture

- Local-only remains the default: `external_providers` is empty unless the
  project authorizes a provider explicitly.
- Provider availability and provider authorization are separate. Discovery
  never changes an allowlist.
- Confidential and restricted data have a hard external ceiling regardless of
  routing configuration.
- Local OpenCode runs keep the isolated environment, private state directory,
  disabled project plugins, bounded output, deadline, and process-group cleanup
  documented in [agent adapters](agent-adapters.md).
- Explicitly authorized external runs inherit the caller's OpenCode
  installation so its own credential resolution works; the harness neither
  reads nor stores those credentials, and project configuration/plugins stay
  disabled for the run.
- An agent profile is not an OS security boundary. Sandbox guarantees remain
  those documented in [security](security.md).

## Known limits

- The OpenCode adapter executes local providers `ollama` and `unsloth`; other
  local provider ids are refused explicitly. External providers use the
  caller's OpenCode configuration.
- Runtime kinds other than `opencode` are registrable inventory but have no
  executable adapter yet.
- Workflows are validated and resolved in dependency order; they do not add a
  second scheduler. Stage execution goes through the same `agent run`/task
  lifecycle.
- External OpenCode sessions are stored by the caller's OpenCode installation,
  not under `.harness/opencode`.
- Agent processes are not retried automatically: side effects and idempotency
  are not known. The existing task attempt budget (`max_attempts`) governs
  whether a failed task can be retried explicitly.
- Agent profile discovery covers project `.opencode/agents/*.md`; global
  profiles are inventory only through the adapter that already loads them.

## Testing

`tests/agents_routing.rs` and `tests/agents_execution.rs` cover config-only
registration, discovered inventory that cannot execute, explicit capability
failures, deterministic precedence, unauthorized providers, private tasks that
never reach external providers, unknown aliases without fallback, advisory hints
that cannot override policy, runtime interchangeability, lease and concurrency
limits, failed executions that never verify a task, and cancellation that reaps
the subprocess group. Real CLI probes are validated against the installed
OpenCode; no external model is called by the test suite.
