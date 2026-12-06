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
