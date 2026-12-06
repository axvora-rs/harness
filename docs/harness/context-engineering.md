# Context Engineering in AXVORA

The AXVORA Context Engine optimizes agentic intelligence for successful, verified engineering outcomes per token. It prevents context window pollution, repeated repository exploration, redundant tool execution, and context drift.

## 1. Unified Architecture

The Context Engine coordinates 14 logical responsibilities without external LLM or vector database dependencies:

| Subsystem | Responsibility | Implementation Anchor |
|---|---|---|
| **Repository Knowledge Graph** | Graphify graph traversal, symbol discovery, impact analysis | `graphify-out/graph.json`, `context::graph` |
| **Semantic Code Index** | Crates, modules, traits, impls, structs, functions, tests | `.harness/context/index/semantic_index.json` |
| **Repository Map** | Aider-style token-budgeted map across LOD 0–4 | `.harness/context/maps/`, `context::repomap` |
| **Documentation Index** | Markdown section index with BM25 RAG search | `.harness/context/index/doc_index.json` |
| **Context Retrieval Engine** | Scoped hybrid queries blending code, docs, and graph | `context::retrieval` |
| **Context Ranking** | Reciprocal Rank Fusion (RRF) with git-change boosting | `context::retrieval::HybridRetriever` |
| **Token Budget Manager** | Profile-based budgets (`minimal`, `balanced`, `deep`, etc.) | `.harness/context/config.toml`, `context::budget` |
| **Context Compression** | RTK terminal output proxy and error-preserving filters | `context::rtk` |
| **Context Cache** | AST and semantic extraction caches | `graphify-out/cache/`, `.harness/context/cache/` |
| **Skill Router** | Progressive skill disclosure and tag-based routing | `context::skills` |
| **Tool Router** | Progressive tool disclosure and bounded parameter calls | `tools/harness/src/cli.rs` |
| **Persistent Memory** | Durable facts, decisions, blockers, and lessons | `.harness/context/memory/agent_memory.json` |
| **Session Recovery** | Clean session state restoration and compaction | `context::memory::compact_session` |
| **Usage Analytics** | Token consumption, savings, and compression tracking | `.harness/context/metrics/usage_metrics.json` |

## 2. Progressive Context Disclosure

Instead of loading thousands of lines of raw source code into context:
1. **LOD 0/1**: Understand high-level workspace roles and crate contracts (`just context-map 1`).
2. **Task Context**: Acquire the task and assemble a budget-bounded package (`just context-task`).
3. **Targeted Query**: Look up exact symbol signatures or doc excerpts (`just context-query "<query>"`).
4. **Impact Analysis**: Trace callers and affected crates before refactoring (`just context-impact "<target>"`).
5. **Direct Source Inspection**: Read only the minimal, authoritative lines needed for implementation.

## 3. Developer & Agent CLI Commands

```sh
just context-init               # Initialize context directories and config
just context-index              # Rebuild code, graph, and doc indexes
just context-update             # Incremental refresh using git-diff and SHA-256
just context-status             # Inspect freshness and index statistics
just context-query "<query>"    # Hybrid RRF search across code and docs
just context-map [0-4]          # Generate token-budgeted repository map
just context-impact "<target>"  # Upstream dependent and caller impact analysis
just context-task [task_id]     # Assemble task context package
just context-compact            # Compact session state into durable memory
just context-usage              # View token savings and RTK compression metrics
just context-benchmark          # Run reproducible optimization benchmarks
just context-doctor             # Validate context engine health and tool status
just context-evaluate           # Run automated context pipeline evaluations
```

## 4. Invariants

- **Authoritative Source Precedence**: The knowledge graph and repository map are navigation aids; source files and executed tests remain the sole authority.
- **Fail-Closed Verification**: Token compression must never turn a failing command into a pass or suppress diagnostic errors.
- **Zero Remote Dependencies**: The Context Engine operates entirely locally with deterministic algorithms.
