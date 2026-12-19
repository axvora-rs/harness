# Repository Knowledge Graph (Graphify Integration)

AXVORA integrates Graphify as an optional repository knowledge graph provider to model architectural relationships, service contracts, call hierarchies, and cross-cutting dependencies.

## 1. Graph Artifacts & Location

The generated Graphify knowledge graph is stored in `graphify-out/`:
- `graphify-out/graph.json`: GraphRAG-ready graph format (5,935 nodes, 14,314 edges across 227 communities).
- `graphify-out/graph.html`: Standalone interactive visualization with aggregated community meta-graph.
- `graphify-out/GRAPH_REPORT.md`: Comprehensive structural report detailing god nodes and community hubs.

## 2. Scoped Query Discipline

**Never load the full `graph.json` (6.2 MB) or `GRAPH_REPORT.md` (59 KB) into the LLM context window.**

Instead, query through the harness CLI:
- `just context-query "<symbol>"`: Scoped symbol resolution and neighbor discovery.
- `just context-impact "<target>"`: Trace upstream callers and dependent crates.

## 3. Provenance & Edge Classification

Every graph edge maintains verified provenance:
- **EXTRACTED (confidence 1.0)**: Explicit syntactic or compiler relationships (AST imports, crate dependencies, direct function calls, file references).
- **INFERRED (confidence 0.55–0.95)**: Semantic similarities or cross-cutting conceptual connections discovered during multi-file analysis.
- **AMBIGUOUS (confidence 0.1–0.3)**: Uncertain inferences flagged for manual inspection.

## 4. Exclusion Rules

The knowledge graph intentionally excludes noisy or sensitive files:
- Build artifacts (`target/`)
- Version control metadata (`.git/`)
- Harness evaluation logs (`.harness/evidence/**`)
- Lockfiles (`Cargo.lock`)
- Binary assets and large images (`assets/branding/*.png`)
- Any `.env` or credentials file

## 5. Architectural God Nodes

The most connected structural hubs in the AXVORA graph:
1. `ModelError` (99 edges) — Unified AI capability and error dispatch
2. `DatabaseError` (90 edges) — Relational persistence failure contract
3. `Harness` (82 edges) — Verification engine and gate coordinator
4. `AuthError` (74 edges) — Identity and authentication boundary
5. `TenantId` (73 edges) — Tenancy isolation contract
