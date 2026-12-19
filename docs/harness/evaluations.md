# Evaluation evidence

Harness evaluation records must derive from captured inputs and results. The
AI evaluation API stores source IDs and a SHA-256 input fingerprint instead of
prompt or retrieval content, then binds the machine-readable result to the
dataset and report hashes. Deterministic fixtures are suitable for acceptance
gates; stochastic model-judge scores are not substituted for those gates.

Run the dedicated gate with:

```sh
cargo nextest run -p axvora-ai --features 'evaluation,prompts,structured-output,tools-mcp,memory-sqlite,retrieval,workflows' --test deterministic_evaluation --test structured_output --test tool_authorization --test memory_isolation --test retrieval_authorization --test ai_workflows
```

Reports are serializable, but the framework does not persist them or publish
quality claims automatically. Store artifacts through the application's
authorized evaluation workflow and retain the dataset version and hashes.

## OpenCode local CLI probe (2026-12-07)

Runtime observed locally: OpenCode `v2.4.5`, Ollama `0.40.21`, model
`custom/lfm2.5:8b` (local Ollama, 128K context). `opencode run --format json`
emitted newline-delimited `step_start`, `text`, and `step_finish` events; the
finish event carried input/output token counts and cost.

| Probe | Input tokens | Output tokens | Cost |
|---|---:|---:|---:|
| Built-in `build`, Harness directory | 82,100 | 59 | 0 |
| Built-in `build`, `/tmp` | 79,907 | 82 | 0 |
| Built-in `plan`, `/tmp` | 80,006 | 111 | 0 |
| Temporary minimal profile, tools denied, scratch directory | 791 | 310 | 0 |

Each probe used the synthetic prompt “Answer exactly OK with no tools or file
changes.” These are single-run observations, not representative coding-task
benchmarks. They show that the built-in profiles in this installation had
large input overhead for this prompt, while a temporary profile with a short
prompt and no tools had much lower input. The test did not identify which
OpenCode instruction or tool definitions account for that overhead.

The OpenCode model list exposed provider/model IDs but no verifiable pricing,
quota, or privacy terms. No external free model was invoked; such models remain
unverified and unsuitable for unpublished, confidential, or security-sensitive
context until those terms are checked.

## AXVORA local adapter verification (2026-12-07)

Runtime: OpenCode `v2.4.5`, Ollama `0.40.21`, model `ollama/lfm2.5:8b`.
Working tree based on `9149952` with uncommitted AXVORA changes. The opt-in
adapter smoke test passed:

```sh
AXVORA_OPENCODE_LOCAL_MODEL=ollama/lfm2.5:8b cargo test -p axvora-harness \
  --all-features --locked local_opencode_run_returns_json_events_and_usage \
  -- --ignored --nocapture
```

The run returned a session ID, text events, and positive input/output token
counts. The test profile deliberately names an external model, but execution
still succeeded against the selected local model; a project plugin marker also
remained absent. This validates the CLI/model/profile boundary for this runtime,
not tool-driven coding correctness or process-tree cleanup on other operating
systems. The host had no system OpenCode configuration; the user's global
configuration was isolated by the adapter's HOME/XDG overrides.

## Runtime availability recheck (2026-12-07)

OpenCode remains installed at `v2.4.5` and Ollama reports `0.40.21`, but the
current `ollama list` returned no installed models. The ignored live adapter
smoke test was therefore not rerun: there is no verified local model to serve
it. No external provider was substituted. The earlier smoke result above is
historical evidence for that runtime state, not a current pass.

The requested Nimble decision-model invocation found no installed `nimble-v3`
model and began a 9.3 GB pull. That pull was interrupted after the CLI reported
roughly 66 MB transferred; no model was added to the installed model list.
Decision routing for this continuation used the existing local AI-OS/Laya
runtime instead. No benchmarks or calibrated routing thresholds were produced.

The OpenCode hardening regression tests now also cover a TERM-ignoring child
process and fail-closed system-configuration path handling. These are local
process tests; they do not establish Windows or other Unix process-tree
behavior.
