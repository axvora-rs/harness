# Coding-agent effectiveness experiment

**Status: PREPARED, NOT EXECUTED. Every productivity claim below is
UNVERIFIED.** No paid inference was run. The harness currently reports
`insufficient-data` for learning value (`learn metrics`), which is the correct
starting state.

## Hypothesis

For AXVORA business-logic tasks, an existing coding agent produces fewer
tokens, interventions, and rework when the harness supplies bounded context,
deterministic routing, and verified knowledge reuse than when it works alone.
The hypothesis is not accepted until the measurements below exist.

## Arms

| Arm | Setup |
| --- | --- |
| **A** | Coding agent alone: the task prompt and the repository. |
| **B** | Agent plus harness context bundle, task lifecycle, and deterministic routing; no learned knowledge reuse. |
| **C** | B plus learning recall from previously verified AXVORA work (`learn recall`, active artifacts only). |

All arms use the same model, machine, task text, and repository snapshot.
Routing and provider policy are identical; only the supplied context differs.

## Task set

Use three Contract Hub requirements that have executable acceptance criteria:
`CH-001` (tenant-owned customers), `CH-003` (authentication and authorization),
and `CH-005` (persistence ports and adapters). Each run must finish with
`fmt`, `test`, and `clippy` passing and an independent review, not only with
agent-declared success.

## Controls and budgets

- One stable source snapshot; record its commit or content hash.
- Three repetitions per arm/task, randomized order, one concurrent execution.
- Wall-clock deadline per run: 15 minutes.
- Hard output cap per run and a fixed model context window.
- Local inference by default. External providers only with explicit
  authorization and only for `public`/`internal` data.
- No paid inference until both a wall-clock deadline and a token/output budget
  are enforceable by configuration. A timeout alone is not a token budget.
- A run that hits a budget is recorded as `timed_out` or `failed`, never retried
  silently.

Relevant knobs:

```toml
[execution]
max_concurrent_agents = 1
default_timeout_secs = 900
max_attempts = 1

[runtimes.opencode]
timeout_secs = 900
max_output_bytes = 4194304
local_providers = ["ollama"]
external_providers = []   # explicit authorization required

[routing]
default_data_classification = "restricted"
max_external_classification = "public"
allow_fallback = false
```

## Measurements

Per run, from real records only:

| Metric | Source |
| --- | --- |
| Wall time | execution record `started_at`/`duration_ms` |
| Input/output tokens, cost | provider usage; `unknown` is never zero |
| Tool calls and events | OpenCode JSON events |
| Gate results | evidence records (`fmt`, `test`, `clippy`) |
| Review findings, rework count | independent review notes |
| Human interventions | counted by the operator |
| Learning overhead/reuse | `learn metrics` (tokens, applications, success rate) |

## Pre-registered success criterion

Arm C is better than A only if it reduces median input tokens or human
interventions by at least 20% **and** never reduces verified gate pass rate.
Arm B is judged the same way against A. Any result with unknown usage is
reported as inconclusive, not as a win.

## Evidence artifacts

- `.harness/agents/executions/*.json` for each agent run.
- `.harness/evidence/*.json` for gate outcomes.
- Learning evaluation reports consumed by `learn evaluate`.
- A results table with arm, task, repetition, metrics, and PASS/FAIL/BLOCKED.

## Stop conditions

- Budget or deadline reached.
- The same gate fails twice for the same reason (diagnose instead of retrying).
- Any unauthorized provider access or data-classification violation.
- Any attempt to mark a task verified from agent output alone.
