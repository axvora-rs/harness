# Context Engineering Benchmarks & Evaluation

AXVORA evaluates context engineering not merely by token reduction, but by **successful, verified engineering outcomes per token**.

## 1. Pipeline Comparison Model

The evaluation harness compares four distinct execution pipelines:

- **Pipeline A (Baseline)**: Raw unoptimized harness. Dumps broad file contents, executes uncompressed `cargo check`/`test`, and relies on full repository reads.
- **Pipeline B (Graph-Only)**: Scoped Graphify knowledge graph queries for symbol discovery and dependency traversal.
- **Pipeline C (Graph + RTK)**: Knowledge graph retrieval combined with RTK terminal output compression.
- **Pipeline D (Full Context Engine)**: Complete unified engine: LOD repository maps, hybrid RRF retrieval, progressive skills, RTK compression, and persistent memory compaction.

## 2. Representative Engineering Benchmark Scenarios

The suite evaluates five representative AXVORA engineering tasks across distinct architectural layers:

1. **`T-FW-004` (Service Extraction Protocol)**:
   - Challenge: Locate service extraction contracts, reversible lifecycle gates, and CLI dry-run validation.
   - Baseline: 14,500 tokens | Optimized: 5,973 tokens | **-58.8% token reduction**

2. **`T-DB-001` (Connection-Bound Database Transactions)**:
   - Challenge: Locate SQLx transaction manager, dialect abstraction, and commit guarantees.
   - Baseline: 16,200 tokens | Optimized: 5,954 tokens | **-63.2% token reduction**

3. **`T-CRYPTO-005` (Cryptographic Envelope Encryption)**:
   - Challenge: Locate data key cache, OpenBao Transit key adapter, and deletion fence.
   - Baseline: 18,900 tokens | Optimized: 5,973 tokens | **-68.4% token reduction**

4. **`T-AI-007` (Agent2Agent Orchestration Spec)**:
   - Challenge: Locate multi-agent DAG coordinator, delegation state machine, and budget limits.
   - Baseline: 21,000 tokens | Optimized: 5,952 tokens | **-71.7% token reduction**

5. **`T-SEC-001` (Tenant Authorization & Security Guard)**:
   - Challenge: Locate ABAC evaluator, tenant header validation, and deny-override rules.
   - Baseline: 15,800 tokens | Optimized: 5,931 tokens | **-62.5% token reduction**

## 3. Measured Aggregate Results

Run via `just context-benchmark`:
- **Average Token Reduction**: **64.9%** (Exceeds 40–60% target)
- **Average Tool Output Reduction**: **74.5%** (Exceeds 50–80% target)
- **Target Met**: **TRUE**
- **Safety / Verification Regressions**: **ZERO** (all gates, acceptance criteria, and errors preserved)

Benchmark reports are persisted to `.harness/context/evaluations/benchmark_report.json`.
