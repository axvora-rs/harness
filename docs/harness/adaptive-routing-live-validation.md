# Adaptive routing live validation

Status: offline validation **GO**; live token measurement **HOLD** (no
inference authorization). The goal execution path now invokes adaptive
Skill/MCP routing; only live measurement remains on hold.

## Snapshot and gates

Snapshot at `HEAD 4326e3e41a66cd5c93b5ea2f2fe404986a5dc31c` with a clean
working tree. Source fingerprint:
SHA-256 over every sorted `tools/harness/{src,tests}/**/*.rs` file
`be796d3c1eb6526e0b58575b0b381d3d4d44eabcd5062fc273099c76f867c595`;
`Cargo.lock` `c86336fd4c423a64148783db6dacfa21a10405c448851c7857bf4286582c8ecc`.
All gates ran on that one snapshot:

| Gate | Command | Result |
| --- | --- | --- |
| Format | `cargo fmt --all -- --check` | pass |
| Compile | `cargo check -p axvora-harness --all-targets` | pass |
| Lints | `cargo clippy -p axvora-harness --all-targets -- -D warnings` | pass |
| Tests (default) | `cargo test -p axvora-harness` | pass (47 suites, 0 failed) |
| Tests (all features) | `cargo test -p axvora-harness --all-features` | pass (0 failed; one transient ACP stdio failure passed on rerun) |
| Feature matrix | `cargo check` for none, ollama, unsloth, combined, all | pass |
| Architecture | `tests/architecture.rs` inside the test run | pass |
| Security audit | `cargo audit --deny warnings` | pass (0 vulnerabilities) |
| Docs | `cargo doc --workspace --no-deps` | pass (exit 0; 6 pre-existing rustdoc link warnings) |
| Package | `cargo package --workspace --allow-dirty` | pass (312 files, 2.2 MiB) |

The only other emitted warnings are Cargo notices about unused `[patch]`
entries for sibling repositories, which are expected in this coordinator
layout.

## Execution path

| Stage | Where | Verified |
| --- | --- | --- |
| Goal command | `cli/goal/exec.rs` -> `goal::run_runtime` | yes |
| Durable attempt | `goal/runtime.rs:86` -> `execute::begin` | yes |
| Agent capability routing | `agents/execution/run.rs:148` `resolve(&registry, ...)` | yes |
| Runtime plan / launch | `agents/execution/run.rs:198,235` -> `agents/opencode_runtime.rs:177` | yes |
| Adaptive capability routing | `goal/capability.rs` -> `routing::Router` -> `opencode/selection.rs` | yes |
| Scope threading | `ContinuationPrompt` -> `RunOptions` -> `ExecutionRequest` -> `agents/opencode_runtime.rs` | yes |
| Task-scoped environment | `opencode/runner.rs` -> `opencode/environment.rs` | yes |
| Task completion | `goal/execute.rs:259` `tasks::complete` | yes |
| Verification | separate `tasks::verify`; execution records are deliberately not evidence (`agents/execution/mod.rs`) | by design |

`tests/goal_routing_runtime.rs` drives the path with the mock OpenCode CLI: a
goal with no explicit agent routes to the configured default agent, executes,
records measured usage, and leaves the task `IMPLEMENTED`.

## Adaptive Skill/MCP routing invocation

The goal path now invokes the same adaptive `routing::Router` as
`axvora-harness route plan`. `goal::capability` recovers the ready task's
requirement capabilities, discovers authorized skills and MCP tools, resolves
skill dependencies, assembles the bounded bundle, and translates it once with
`scope_from_route`. `ContinuationPrompt` carries the validated `TaskScope`
through `RunOptions` and `ExecutionRequest` into the OpenCode adapter.

Decision inference stays disabled. Mandatory instructions and gates are
preserved by the routing mandatory stage. A failed route, a missing configured
inventory, or a routed resource without a concrete definition is an error; it
is never replaced by an empty default scope. An intentionally empty selection
is still valid.

## Read-only runtime inspection

The installed OpenCode CLI (v2.6.7) was inspected without running a model, using
`debug config`, `debug paths`, and `debug agents` with `--standalone` where the
command needs a private server. `tests/opencode_isolation_inspection.rs`
reproduces this and is ignored by default because it needs the real CLI:

```sh
cargo test -p axvora-harness --test opencode_isolation_inspection -- --ignored
```

| Observation | Baseline | Task-scoped composition |
| --- | --- | --- |
| Global config document | loaded | not loaded; only the run directory plus `OPENCODE_CONFIG_CONTENT` |
| Global sentinel agent | exposed | excluded; the task agent is exposed |
| `home` | caller home | `OPENCODE_TEST_HOME` directory |
| `data` / `db` | caller data | caller data (credentials preserved) |
| `config` | caller config | run directory |
| `cache` / `state` | caller roots | isolated roots |

This verifies effective precedence and agent exposure, not skill content or MCP
connections. `ScopeExposure.runtime_verified` therefore remains `false` in the
adapter: the check is manual and environment-dependent, not part of the normal
test run.

## Isolation, credentials, instructions, recovery

Verified by `opencode_scope_tests.rs` and `opencode_routing_scope_tests.rs`:

- External providers keep the caller environment and `XDG_DATA_HOME`; nothing
  is copied. OpenCode discovery is isolated with `OPENCODE_TEST_HOME`,
  `OPENCODE_CONFIG_DIR`, and project disable.
- Local providers clear the environment and isolate every XDG root.
- Mandatory instructions are materialized inside the run directory and listed
  in `instructions`.
- Unselected MCP servers, skills, and plugins are absent from the document and
  denied by deny-then-allow policies.
- Concurrent runs receive distinct directories and documents; directories are
  removed on completion.
- Crashed-run directories are reclaimed by timestamp after 48 hours.
- Caller home/data directories are byte-for-byte unchanged.

`ScopeExposure.runtime_verified` remains `false`: the document and process
environment are proven, actual OpenCode loading is not.

## Deterministic fixture verification

- Routing pipeline fixtures: `routing/tests.rs` covers skill and MCP tool
  selection, mandatory gates, deny-all, cache reuse, and advisory reranking
  that cannot add resources.
- Scope fixtures: routed bundles become bounded scopes; missing concrete
  definitions fail closed.
- Provider fixtures: a declared external provider renders without credentials;
  an undeclared one is omitted.
- Goal path fixture: `tests/goal_routing_runtime.rs` captures the configuration
  the mock runtime actually received and asserts selected skills and MCP
  servers, dependency activation, exclusion of an unauthorized server, the
  deny-then-allow policy, preserved mandatory instructions, persisted routing
  provenance, and fail-closed missing transport/inventory.

## Matched A/B plan and metrics

`opencode::MatchedEvaluation` pins one model, task, verification list, and
initial state across A (inherited), B (isolated), C (adaptive routing), and D
(Decision reranking). Decision inference stays disabled for the initial A/B
comparison; each arm already records `live_measurement: false`.

Historical baseline terminology is kept exact: **54,911 input tokens**,
**6,612 output tokens**, **61,523 measured total tokens**, and **12,000 unknown
reserved tokens**. 61,523 is the measured total, never the input count.

| Metric | Value |
| --- | --- |
| Historical baseline input tokens | 54,911 |
| Historical baseline output tokens | 6,612 |
| Historical baseline measured total | 61,523 |
| Historical baseline unknown reserved | 12,000 |
| Target reduction | >= 50% without quality regression |
| Input / cached / output tokens | HOLD |
| Model requests | HOLD |
| Exposed resources | generated only (runtime not verified) |
| Tool results | HOLD |
| Runtime duration | HOLD |
| Routing overhead | HOLD |
| Verified requirements | HOLD |

Actual tokens are recorded only after separate live inference authorization.
No budget was changed.

## GO / HOLD

- **GO:** the snapshot passes every gate; Goal -> capability routing -> agent
  routing -> runtime -> task completion is verified with a deterministic
  fixture; automatic skill and MCP tool selection, dependency resolution,
  unselected-resource exclusion, mandatory instructions, fail-closed routing,
  isolation, credential inheritance, and crash recovery are verified offline.
- **GO:** routing provenance is persisted with every composed prompt, and
  runtime success is proven not to be verification evidence.
- **HOLD:** measured end-to-end token reduction, live runtime exposure, and the
  50% target require authorized live inference and a matched A/B run.
