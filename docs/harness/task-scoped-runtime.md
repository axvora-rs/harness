# Task-scoped runtime isolation

Status: implemented and verified offline. Live token-reduction claims remain
**HOLD** until separate inference authorization.

The OpenCode adapter runs one task with one bounded capability surface. Provider
authorization, model selection, runtime configuration, environment isolation,
capability discovery, activation, and execution stay separate decisions:
`OpenCodeRunner` validates the first three, `opencode::environment` owns
isolation, `routing` owns discovery and selection, and the supervised process
owns execution.

## Isolation layers

No single environment variable is sufficient, so isolation is layered:

| Layer | Mechanism | Source |
| --- | --- | --- |
| Global config directory | `OPENCODE_CONFIG_DIR` replaces it | `packages/util/src/global.ts` |
| Inline document | `OPENCODE_CONFIG_CONTENT` layers above files, it does not exclude them | `packages/core/src/config.ts` |
| Project config and project instructions | `OPENCODE_CONFIG_PROJECT_DISABLE=1` | `packages/cli/src/server-process.ts` |
| `.agents` / `.claude` compatibility roots | `OPENCODE_TEST_HOME` (external) or `HOME` (local) | `packages/core/src/config/discovery.ts` |
| Defence in depth | `policies` deny `*` then allow only selected provider, MCP servers, skills, plugins | `packages/core/src/config/plugin/policy.ts` |

Managed system configuration still loads, and managed policies still evaluate
last-match-wins in their favour, so isolation never lifts an organization's
restrictions.

## External versus local runs

- **External authorized provider:** the caller's environment and credential
  store (`XDG_DATA_HOME`) are inherited, never copied. The real `HOME` stays
  available to credential helpers while `OPENCODE_TEST_HOME`, cache, and state
  are redirected. Provider credentials keep working.
- **Local provider:** the environment is cleared and every XDG root is placed
  under `<project>/.harness/opencode`, as before.

Both paths write the same generated document into an owner-only
`run-config-<pid>-<nanos>-<counter>` directory that is removed on completion,
drop, timeout, or cancellation. Directories from crashed runs are reclaimed on
the next run only when they are older than the retention window, owned by the
same user as the state root, and their owning process is provably gone; a live
or unverifiable owner is always kept.

## Generated configuration

`opencode/scope.rs` renders only:

- the authorized provider and model (a provider definition only for a local
  endpoint or an explicitly declared external provider);
- the selected agent, its step bound, and an optional native-tool ruleset;
- selected MCP servers, with tool names recorded from the inventory;
- selected skill directories;
- mandatory instructions (inline text is materialized as a file);
- explicitly authorized plugins;
- deny-then-allow policies for provider, MCP, skill, and plugin use.

`opencode/selection.rs` maps an existing `RouteOutcome` into that scope. It
reuses `TaskCapabilityBundle`, `SkillRecord`, and `McpInventory`; a routed
resource without a concrete definition fails closed. Decision reranking stays
disabled by default (`RouteRequest::new`).

Goal execution supplies this scope automatically: `goal::capability` routes the
ready task, `ContinuationPrompt` carries the validated `TaskScope`, and
`goal::run_runtime` threads it through `RunOptions` and `ExecutionRequest` into
the adapter. MCP inventory comes from `[goals] mcp_inventory`,
`[goals] mcp_allow`, and `[goals] max_mcp_tools`; skills stay authorized by the
reviewed lock.

## Generated versus exposed

`ScopeExposure` reports what the generated document claims. It keeps
`runtime_verified: false` unless a real runtime confirms it, and records known
limits: MCP policy is server-scoped (tool names are inventory only) and native
tool rules still need a runtime check.

The installed OpenCode binary (v2.6.7 here) can resolve configuration without
inference via `opencode debug config --standalone`.
`opencode_effective_tests.rs::installed_opencode_loads_only_the_generated_task_scope`
runs that command against a generated scope and verifies from OpenCode's own
resolved configuration that:

- the selected skill directory is loaded and an unselected sibling is not;
- the selected MCP server is present;
- an inherited global MCP server and plugin planted in the isolated `HOME` are
  absent;
- the mandatory instruction is materialized as a file the runtime loads.

The test is `#[ignore]`d because it needs the installed binary
(`cargo test -p axvora-harness --lib effective -- --ignored`). It proves
configuration loading, not model-visible tool exposure during a session, so
`runtime_verified` stays `false`. Read-only inspection (`debug config`,
`debug paths`, `debug agents`) confirmed configuration precedence, path
isolation, and agent exclusion; see
[adaptive-routing-live-validation.md](adaptive-routing-live-validation.md).

## Offline verification

`opencode_scope_tests.rs` and `opencode_routing_scope_tests.rs` cover external
and local isolation, provider and policy boundaries, unselected
MCP/skill/plugin exclusion, mandatory instruction preservation,
precedence-relevant variables, concurrent configuration directories, stale-run
recovery (including retention of live run directories), no caller-directory
mutation, scope bounds, route-to-scope reuse, and fail-closed missing sources.
`opencode_effective_tests.rs` additionally verifies effective configuration
loading with the installed binary. `tests/goal_routing_runtime.rs` drives the whole
Goal path with a mock runtime and inspects the configuration the process
actually received.

## Matched evaluation

`opencode::MatchedEvaluation` pins the same model, task, verification criteria,
and initial state for four arms:

| Arm | Configuration |
| --- | --- |
| A | existing inherited environment |
| B | isolated task-scoped environment |
| C | B plus adaptive skill and MCP routing |
| D | C plus optional Decision reranking |

No arm changes a budget, and every arm records `live_measurement: false`.
Actual tokens are measured only after separate live inference authorization.

## GO / HOLD

- **GO:** task-scoped configuration is integrated into the existing adapter and
  verified offline; external providers execute with isolated configuration
  while keeping authentication.
- **HOLD:** measured token reduction. It needs authorized live inference and
  the matched A/B/C/D run.
