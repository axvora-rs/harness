# Context Engineering Benchmarks & Evaluation

AXVORA evaluates context engineering not merely by token reduction, but by **measured, reproducible outcomes on the actual project corpus**. Every figure in a benchmark report is computed at run time from the project passed to the command; no baseline, allowance, or compression percentage is hardcoded.

## 1. Measured pipelines

For each probe query the suite measures, on the same corpus snapshot:

- **Baseline (grep-and-dump)**: tokens of every corpus file mentioning a query term, as a naive full-file dump would cost.
- **Graph-only**: tokens of the rendered knowledge-graph hits for the query, or `null` when no graph is loaded.
- **Full pipeline**: tokens of the rendered hybrid-retrieval hits. The measured LOD-2 repository-map size is reported once per report (`repository_map_tokens`) as shared session context, not charged per query.
- **Tool bytes**: raw vs. compressed bytes after running the deterministic RTK fallback compressor over the matched corpus text (a corpus-derived sample, not a live `cargo` run).

Token figures use the documented `estimate_tokens` heuristic (max of chars/3.8 and words×1.3). They are estimates for relative comparison, not model-tokenizer counts; the report records the estimator used.

Probe queries are derived deterministically from public type symbols (structs, traits, enums with at least eight characters) in the loaded semantic index (up to five evenly spaced names). Without an index, fixed probe queries are used and scenarios with no matching corpus file are skipped. An empty corpus yields an empty scenario list, zero averages, and `target_met: false`.

## 2. Corpus definition

- Extensions: `.rs`, `.md`, `.toml`, `.txt`.
- Excluded directories: `.git`, `.harness`, `target`, `graphify-out`, `node_modules`.
- Caps: at most 2000 files (deterministic sorted prefix), at most 1 MiB per file.

The report records `corpus_file_count`, `corpus_bytes`, and `corpus_tokens` for the exact snapshot measured.

## 3. Target semantics

`target_met` is true only when at least one scenario was measured, every scenario retrieved at least one hit, average token reduction is at least 40%, and average tool-byte reduction is at least 50%. On small fixtures these thresholds are routinely not met; that is reported honestly instead of adjusted to pass.

## 4. Running

Run via `just context-benchmark` or `axvora-harness context benchmark`. Reports persist to `.harness/context/evaluations/benchmark_report.json` and include per-scenario retrieval hit counts and elapsed milliseconds, plus the harness version.

Historical note: earlier versions of this document reported fixed baselines (14,500–21,000 tokens) and fixed reductions (64.9% / 74.5%). Those values were constants in the benchmark implementation, not measurements, and have been removed.
