# Terminal Output Optimization & RTK Integration

Verbose build, test, and git outputs represent 50–80% of accidental token waste in agentic workflows. AXVORA integrates **RTK (Rust Token Killer)** alongside deterministic fallback filters to minimize token usage while preserving error diagnostics.

## 1. RTK Architecture & Compression Rates

RTK acts as a CLI proxy intercepting command executions:
- Strips ASCII banners, download progress bars, and compilation success lists.
- Groups compiler warnings and lint errors by file.
- Shows only failed test assertions and panic traces while suppressing hundreds of passing test lines.
- Achieves **60% to 90%** output byte reduction with sub-10ms overhead.

## 2. Invariants: Diagnostic & Error Preservation

- **Fail-Closed**: Compression must never convert a non-zero exit status into a success.
- **Full Error Retain**: Every `error:`, `FAILED`, file path pointer (`-->`), and line number is preserved.
- **Stack Trace Integrity**: Panics and backtraces necessary for debugging are never truncated.
- **Raw Evidence Archiving**: Every command executed via the harness records its full unedited output under `.harness/evidence/raw_commands/<timestamp>_<cmd>.raw.log`.

## 3. Supported Commands & Aliases

| Native Command | RTK Optimized Invocation | Average Reduction |
|---|---|---|
| `cargo check --workspace --all-targets` | `rtk cargo check --workspace --all-targets` | ~75% |
| `cargo clippy --workspace --all-targets` | `rtk cargo clippy --workspace --all-targets` | ~70% |
| `cargo test --workspace` | `rtk cargo test --workspace` | ~85% |
| `cargo nextest run --workspace` | `rtk cargo nextest run --workspace` | ~80% |
| `git status` | `rtk git status` | ~65% |
| `git diff` | `rtk git diff` | ~70% |

## 4. Usage Analytics

Track cumulative token savings and compression rates:
```sh
just context-usage
```

Example report metrics:
```
- Raw tool output bytes: 124,500 bytes (~31,125 tokens)
- Compressed tool bytes: 31,125 bytes (~7,781 tokens)
- Net bytes saved: 93,375 bytes (~23,344 tokens)
- Overall tool compression rate: 75.0%
```
