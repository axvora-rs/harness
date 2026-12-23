# Adaptive capability discovery and routing

The routing layer (`tools/harness/src/routing/`) federates the harness's
existing inventories behind one discovery interface and resolves a task into a
bounded capability bundle. It is a composition layer: it owns no registry, no
context engine, no agent runtime, and no MCP transport.

## Layers

| Layer | Module | Responsibility |
| --- | --- | --- |
| Identity | `routing/identity.rs` | `ResourceId` (`kind:name`), provenance, scope precedence, availability, Level-0 descriptor |
| Discovery | `routing/discovery.rs` | `DiscoverySource` adapters merged into `FederatedCatalog`; duplicate identities resolved by scope |
| Retrieval | `routing/lexical.rs`, `routing/fusion.rs` | Dependency-free BM25 and reciprocal-rank fusion |
| Policy | `routing/policy.rs` | `Action::{Discover,Activate,Execute}`, deny-by-default `Authorization`, trust and approval vocabulary |
| Skills | `routing/skills.rs` | Applicability, approval, version window, prerequisite tools, dependency closure with cycle detection, token budget |
| MCP tools | `routing/mcp.rs` | Permission-first tool indexing, namespaced ids, schema revisions, list-change invalidation, revision-bound pagination |
| Routing | `routing/pipeline/` | Short-circuiting stages, validated cache, optional advisory stages, bundle assembly and validation |
| Disclosure | `routing/bundle.rs` | Levels 0-3 rendering, mandatory content preserved at every level |

## Resolution order

1. Mandatory instructions and gates are recorded in the bundle.
2. Discovery metadata is filtered, then authorized for `Discover`.
3. Explicit identifiers are resolved (missing or unauthorized is an error) and
   required capabilities are matched.
4. Deterministic project rules run.
5. A validated cache entry may short-circuit retrieval.
6. BM25 retrieves lexical candidates (skipped when explicit ids fully satisfy a
   request with no required capabilities).
7. Optional semantic retrieval runs only when the candidate set is ambiguous.
8. Optional advisory reranking runs only when ambiguous; it can reorder
   eligible candidates but never add one.
9. Skill dependencies are resolved with cycle and budget checks.
10. Authorized MCP tools are exposed from the already-listed inventory.
11. Every exposed resource is revalidated against the catalog, policy,
    revision, and budgets before the bundle is returned.

`RouteOutcome` distinguishes what was discovered, selected, activated (bundle
skills plus dependencies), and exposed (tool/schema references). A
recommendation is not evidence of runtime context reduction.

## Security invariants

- Authorization is checked before retrieval and again before exposure; the
  default policy (`DenyAll`) permits nothing.
- MCP tool ranking happens after permission filtering, so forbidden tool names
  never reach the index or the prompt.
- MCP annotations (`readOnlyHint`, `destructiveHint`, ...) are recorded as
  untrusted advisory data and are never authorization evidence.
- Schema identity is revalidated before execution (`McpInventory::revalidate`);
  a changed schema is an error, never a silent substitution.
- Cached routes are reused only after every selected resource is revalidated
  against the current catalog revision, content revision, and policy.
- Mandatory instructions and quality gates are rendered at every disclosure
  level and are never removed by ranking.
- Skill content is untrusted until approval and trust checks pass; no SKILL.md
  body is read during discovery or routing.
- Dependency expansion is bounded by cycle detection, depth, and token budget.

## CLI

```sh
# Deny by default: nothing routes unless granted.
axvora-harness route plan "tenant isolation audit" \
  --allow 'skill:*' --allow 'mcp_server:github' --allow 'mcp_tool:*' \
  --mcp-inventory inventory.json --mcp-query "create issue" --level 2

# Requirement-scoped, machine-readable bundle.
axvora-harness --json route plan --requirement REQ-001 \
  --allow 'skill:*' --allow 'mcp_tool:*'
```

`inventory.json` is `{"servers": [ ...McpServerRecord... ]}` produced by the
existing MCP infrastructure. The command never connects to a server.

## Reuse matrix

| Existing contract | Reused for | New code |
| --- | --- | --- |
| `capability::CapabilityCatalog` | Version-aware capability inventory | Nothing (routing consumes it) |
| `context::SkillCatalog` / frontmatter parser | Skill metadata and version bounds | `SkillRecord` adapter, dependency and approval fields |
| `agents::routing` | Deterministic-first, advisory-only pattern; reason codes | Generic resource reasons, not a second agent router |
| `decision::DecisionRouter` / `consumers` | Optional reranking and abstention boundary | `Reranker` trait only; no new decision engine |
| `context::task_context` / `goal::compose` | Bundle is a new input, not a second context engine | `TaskCapabilityBundle` |
| `learning::recall` | Approved-knowledge injection point | Not yet wired (see HOLD) |
| `mcp` / `mcp_http` | Protocol negotiation and server-side adapter | Client-side inventory index only; no transport |

## Current limitations

- MCP tool discovery operates on an inventory file; live `tools/list`
  pagination and `list_changed` handling are modeled (`ToolPage`,
  `invalidate`) but not yet driven by a real client connection.
- Runtime exposure is a recommendation. OpenCode loads skills progressively
  and namespaces MCP tools; Codex supports deferred tool search. Neither is
  driven by this CLI yet.
- Semantic retrieval and Decision Model reranking are trait seams with no
  production provider wired in this phase.
- Learning feedback records nothing yet; approved knowledge is not auto-promoted.

## Goal integration

`goal::capability` routes every continuation through this pipeline instead of
the ad-hoc tag loop. It adapts the reviewed skill-lock inventory
(`records_from_lock`), registers skills and the configured MCP inventory as
discovery sources, grants activation only to locked skills and explicitly
allowed MCP resources, and resolves a request built from the goal, the ready
task, and the in-scope requirement capabilities. Tag routes remain explicit
requirements, so existing behaviour is preserved while version, approval,
trust, dependency, budget, and MCP schema checks apply. Decision reranking is
never requested.

`tests/goal_engine.rs::goal_prompt_routes_skills_through_the_adaptive_pipeline`
proves the invocation is automatic during real goal prompt composition, not
only in the `route plan` CLI. `tests/goal_routing_runtime.rs` proves the
generated runtime configuration: automatic skill and MCP tool selection,
dependency resolution, unselected resource exclusion, mandatory instruction
preservation, fail-closed missing definitions/inventory, persisted routing
provenance, and that runtime success is not verification evidence.

The routed bundle is translated once by
`opencode/selection.rs::scope_from_route` into the task-scoped runtime surface.
`ContinuationPrompt` carries the scope to `goal::run_runtime`, then through
`RunOptions` and `ExecutionRequest` into the OpenCode adapter, which renders it
as the task configuration document. A routed resource without a concrete
definition fails the run; a failed route is never replaced by an empty scope.
An absent scope still yields the adapter's deny-by-default empty surface.

MCP inventory is configured with `[goals] mcp_inventory` (default
`.harness/mcp-inventory.json` when present), `mcp_allow` patterns, and
`max_mcp_tools`. Skills remain authorized by the reviewed lock.

Each prompt record additionally persists `RoutingEvidence` (schema 1): stage,
catalog and policy revisions, selected and rejected identities, bounded reason
codes, and budget/estimate. It contains no prompt text, schema bodies, or
credentials, and older records deserialize unchanged.

## Learning observation

Not yet connected to the Learning Engine. Routing evidence is now persisted
with every composed prompt (`GoalPromptRecord.routing`), which is the provenance
a future experience would cite. The Learning Engine's automatic observation is
driven by task verification, and connecting routing evidence requires either a
new experience kind or a routing-specific candidate contract. Because P3 is
gated on verified *execution* evidence and no live execution has been
authorized, no learning connection was improvised. Routing never writes to the
learning store on its own, and no knowledge is auto-approved.

## Evaluation plan

Compare eager exposure, deterministic routing, BM25, hybrid (BM25 + semantic),
hybrid with Decision reranking, and routing with approved learned knowledge on
independent tuning and evaluation sets. Report Precision@K, Recall@K, MRR, NDCG,
required-resource coverage, abstention quality, false negatives, p50/p95/p99
latency, cold/warm discovery, index-update overhead, peak RSS, actual
skill/tool exposure, actual model tokens, unnecessary activation, verified task
completion, and time per verified requirement. Estimated and actual usage are
reported separately. No comparative numbers are claimed yet: this phase has no
evaluation dataset or baseline harness.

## Decision

- **GO** for deterministic federated discovery, skill routing, permission-first
  MCP tool indexing, progressive disclosure, bundles, and the advisory Decision
  boundary: implemented and unit-tested with no new dependencies.
- **HOLD** for semantic retrieval, Decision Model reranking in production,
  live MCP client integration, and learned routing knowledge: they require
  authorized providers/models, a real MCP connection, and an evaluation
  dataset that this phase does not have. They are not silently stubbed.
