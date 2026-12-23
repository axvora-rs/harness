# Runtime context profile and routing feasibility

Status: investigation complete; live savings **unmeasured**. This document
attributes what is observable, separates it from what is not, and records the
runtime levers that actually exist at the inspected revisions.

## Measured baseline (one pilot invocation)

| Measure | Value | Source |
| --- | --- | --- |
| Input tokens | 54,911 | goal usage entry (runtime `step_finish`) |
| Cached input tokens | 0 reported | same |
| Output tokens | 6,612 | same |
| Total measured | 61,523 | same |
| Unknown recovered hold | 12,000 | goal recovery (never counted as measured) |
| Harness task prompt | 1,913 chars ≈ 504 tokens | prompt composer |
| Runtime duration | 275,481 ms | runtime execution record |

The harness-generated prompt is ≈1% of the measured input. Optimizing only the
prompt cannot reach the 50% target.

## Method

- Inspected the installed `opencode` v2.6.7 CLI and the pinned checkout at
  `axvora-research/upstream/goals/opencode` (`fc932c8c`, MIT).
- Inspected the harness adapter source in this repository.
- No proxy or gateway was introduced for profiling.
- No live inference was run: no separate evaluation budget is authorized.

## Attribution

| Component | Status | Evidence |
| --- | --- | --- |
| Total input/output | **Measured** | `step_finish` usage parsed by `opencode/events.rs` |
| Harness prompt | **Measured** (chars) / estimated tokens | `goal prompt` output, 1,913 chars |
| System prompt, agent instructions, AGENTS.md, skill metadata/content, MCP and native tool schemas, tool results, history, subagent turns | **Unavailable per bucket** in the harness | The adapter parses only `step_finish`; OpenCode's bucket model is not exposed through `opencode run --format json` |
| Global skill catalog cost | **Estimated** from a prior AXVORA session note (~68k tokens/step for the 782-entry catalog) | Not re-measured here |
| Cached input | **Measured as reported**: 0 | The runtime reported no cached tokens |
| Reasoning/compaction | **Unavailable** | Not emitted in the adapter's event subset |

OpenCode itself has a per-bucket attribution model
(`packages/core/src/session/context-usage-classify.ts`, `BucketID` in
`packages/schema/src/session-context-usage.ts`: codemode, files, shell, agents,
media, compaction, notices, skills, agents_global, agents_local, mcp,
cm_catalog, baseline, reasoning, chat) exposed through its server API. The
harness adapter does not consume that API, and its standalone server is
private to the run, so the split is unavailable without a new integration.

## Root cause of the overhead

`opencode/environment.rs` shows two distinct execution environments:

- **External authorized runs** (`configure_external_environment`): inherit the
  caller's global OpenCode installation and configuration. Only project-level
  config, Claude Code integration, and Claude skills are disabled. Global
  agents, skills, MCP servers, plugins, and AGENTS.md remain loaded.
- **Local runs** (`configure_local_environment`): write an isolated config
  with `mcp.servers = {}`, `plugins = []`, one provider/model, and one agent.

The pilot used the external path. The 54.9k input is therefore dominated by the
inherited global environment, not by AXVORA state. This is consistent with
(but not proven by) the measured total; per-bucket proof would require the
OpenCode context-usage API.

## Verified runtime levers

From `packages/schema/src/config.ts` and `config/` at `fc932c8c`:

- `policies` and `permissions`: ordered rules including `mcp.use`, `skill.use`,
  and `plugin.use`; authorization can precede resource use.
- `agents`: per-agent overrides (model, tools/instructions where supported).
- `tool_output`: truncation thresholds for tool results.
- `mcp`: server configuration (and therefore selection).
- `compaction`: reserve, trigger, and background summary behavior.
- `skills`: additional discovery paths; this is not a per-task deny list.
- `providers.<id>.models.<id>.tools`: model-level tool declarations where the
  provider supports them.
- `OPENCODE_CONFIG_CONTENT` / `OPENCODE_CONFIG_DIR`: layering points the
  harness already uses for local runs.

`opencode run --help` exposes no token or max-token flag. Deferred tool
loading and skill filtering are not exposed as CLI flags at this revision.

## Adaptive routing assessment

- **Deterministic first step already exists**: the goal prompt selects skills
  from requirement tags and includes metadata only, not full skill bodies.
- **Runtime exposure is the gap**: the harness's SkillLock does not govern what
  the external OpenCode process loads. Reporting routing decisions as token
  savings would be false.
- **A supported integration path exists but is unverified**: passing a
  task-scoped `OPENCODE_CONFIG_CONTENT` for external runs, or running through
  the isolated local environment. Both change runtime behavior and must be
  measured live before any claim. Task-scoped isolation is now implemented and
  verified offline; see [task-scoped-runtime.md](task-scoped-runtime.md).
- No new routing engine, gateway, or registry was added.

## Execution ownership (P3)

- Two executions existed for one goal: one live invocation that completed and
  one orphaned attempt with no surviving process.
- The orphan's 12,000-token hold was recovered as **unknown** usage, not as
  measured usage, and the attempt became `interrupted`.
- The goal's acceptance criteria reached 2/2 with fresh gate evidence while
  its budget was exhausted; completion evidence and execution status are
  stored separately, so budget exhaustion did not fabricate or erase
  verified progress.
- Session identity is keyed by agent name, so concurrent processes using the
  same agent name share one session id; task leases and goal lease epochs are
  the actual fencing mechanism.

## Comparative evaluation (P5)

**BLOCKED.** It requires live inference under a separate authorized budget.
The previous pilot authorization was consumed (73,523 charged against a
30,000 soft target) and the task explicitly forbids treating an engineering
target as a proven result. No A/B/C/D comparison was run.

## GO / HOLD

- **GO (investigation)**: the overhead source is identified at the
  configuration boundary; the harness prompt is not the problem; OpenCode's
  bucket attribution and supported config levers are documented.
- **HOLD (optimization claims)**: no measured reduction exists. The next
  authorized experiment should compare the isolated local environment against
  the external environment on a matched task, then test task-scoped policy
  filtering, before any 50% claim.
