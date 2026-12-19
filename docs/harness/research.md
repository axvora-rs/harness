# Runtime architecture research

Research snapshot: 2026-12-15. Repositories listed below were shallow-cloned
outside the product checkout at `/Users/snow/.codex/research/axvora-harness`;
the recorded SHA is the inspected HEAD. Evidence refers to implementation
source, not README-only claims. Upstream code is analyzed for architecture and
has not been copied into AXVORA.

## Research matrix

| Principle | Reference and concrete source | Strength / limitation | Security / performance implications | AXVORA decision and measurable value |
|---|---|---|---|---|
| Long-running agent lifecycle | OpenHands `src/api/agent-server-compatibility.ts` and `src/services/agent-state-service.ts`; Anthropic long-running harness describes initializer plus incremental coding sessions and durable handoff artifacts. | Separates setup from bounded work sessions; application-specific workflow and model-dependent. | Durable artifacts reduce context replay; stale or poisoned artifacts can mislead subsequent sessions. | **ADAPT**: keep task, session, requirement, and evidence state deterministic; measure recovered task completion and repeated-context bytes. |
| Agent loop and compaction | Codex `codex-rs/core/src/compact.rs`, `codex-rs/core/src/codex_thread.rs`; OpenCode `packages/core/src/session/session.ts` and `packages/core/src/session/execution.ts`. | Session history and compaction are explicit lifecycle operations; context summaries remain lossy and provider behavior differs. | Bound history/context costs; summary omission can lose requirements. | **ADAPT**: preserve exact requirements, policy and acceptance criteria outside model summaries; evaluate recall on fixed long-horizon traces before automated compaction. |
| Durable execution / recovery | Temporal `service/history/workflow_rebuilder.go`, `service/history/interfaces/mutable_state.go`; AXVORA already has file snapshot journals and lease recovery in `tools/harness/src/store/mod.rs` and `store/session.rs`. | Event history supports reconstruction; high operational complexity and persistence overhead. | Replay can improve crash recovery but event histories can grow; side effects require idempotency. | **ALREADY IMPLEMENTED / ADAPT**: do not duplicate lease and transaction recovery. Add crash-point tests to existing journal and task lease logic; measure recovery correctness and recovery time. |
| Context engineering | Aider `aider/repomap.py` (repository map and token-bounded ranking); SWE-agent `sweagent/agent/history_processors.py`; Anthropic context engineering paper. | Selective context is cheaper than full dumps; ranking can omit relevant symbols and exploration adds latency. | Smaller prompts reduce tokens and exposure; retrieval misses can hurt correctness. | **ALREADY IMPLEMENTED / ADAPT**: AXVORA has repository map, retrieval, budgets, and task context. Measure selected tokens, retrieval recall, latency, and completion against fixed tasks. |
| Tool interface and output shaping | SWE-agent `sweagent/tools/tools.py`; OpenCode session runner; Anthropic tool-design guidance. | Narrow tools and concise structured observations reduce ambiguity; excessive abstraction fragments actions. | Validate schemas and output size; every tool is an authority boundary. | **ADAPT**: preserve narrow CLI actions and structured evidence, use bounded output. Benchmark calls/task, retries/task, and response bytes. |
| Capability negotiation | MCP Rust SDK conformance server `conformance/src/bin/server.rs` (missing-capability errors and cooperative cancellation); current MCP lifecycle specification. | Negotiation makes incompatibility explicit; transport-specific versions still need adapters. | Prevents assuming unsupported functions; declarations remain untrusted and do not replace authorization. | **ADOPT**: introduce `CapabilityManifest` v1 in core, map existing OpenCode metadata, and reject incompatible version / missing needs. Measure manifest serialization and negotiation cost; no performance claim until benchmarked. |
| Sandbox and policy | Codex `codex-rs/core/src/exec.rs`, `codex-rs/core/src/safety_tests.rs`; Wasmtime `crates/wasmtime/src/runtime/store.rs`. OpenAI documents OS sandbox boundaries and the costs of disabling network access. | Capability-limited execution can reduce blast radius; platform-specific sandboxes and compatibility tradeoffs remain. | Strong reduction of filesystem/network authority; escape and ignored-file paths require defense in depth. | **ADAPT**: keep policy outside adapters; do not claim sandbox isolation until an execution backend is implemented and tested per OS. Measure blocked unauthorized operations and allowed workflow pass rate. |
| Async cancellation | Tokio `tokio/src/runtime/task/harness.rs` implements task cancellation state transitions and drop behavior. | Cooperative/runtime cancellation protects task lifecycle; external process termination still needs explicit orchestration. | Limits wasted compute and shutdown delay; cancellation is not rollback for side effects. | **ADAPT**: define cancellation semantics with subprocess/process boundaries before adding token dependency. Measure cancel-to-stop latency and orphan process count. |
| Provider/plugin interoperability | Terraform `internal/plugin6/grpc_provider.go`; MCP Rust SDK `crates/rmcp/src/service.rs`; Kubernetes `staging/src/k8s.io/apimachinery/pkg/runtime/scheme.go`. | Versioned schemas and explicit registration enable independent implementations; protocol/version matrices add maintenance burden. | Boundary validation and explicit compatibility errors; external data remains untrusted. | **ADAPT**: begin with serialized versioned contracts; choose stdio JSON-RPC/MCP only after contract fixture demonstrates need. Measure adapter compatibility and failure isolation tests. |
| Independent verification | SWE-agent `sweagent/agent/reviewer.py`; AXVORA `tools/harness/src/tasks/verify.rs` and evidence fingerprinting. | Independent gates provide reproducible evidence; self-review is not truly independent if it shares execution assumptions. | Fail-closed verification prevents unsupported success claims; running untrusted gates needs process limits. | **ALREADY IMPLEMENTED / IMPROVE**: verification state and fresh evidence exist. Add a fixture where a successful agent response cannot bypass a failing gate; track false-pass rate (target 0). |
| Search and resource efficiency | ripgrep `crates/core/search.rs` and ignore traversal; Aider repo map. | Streaming/parallel search and ignore rules scale; CPU and filesystem contention depend on repo and workload. | Respect ignore boundaries; symlink and generated-file traversal need explicit control. | **ADAPT**: retain bounded, ignore-aware lexical search and benchmark representative repositories before optimization. Measure wall time, peak RSS, files scanned and result recall. |
| Telemetry | OpenTelemetry Rust `opentelemetry/src/trace/tracer_provider.rs` and SDK provider modules. | Exporter abstraction permits backend replacement; instrumentation can add latency and expose sensitive fields. | Redact secrets and bound queues; exporters should not block core execution. | **ADAPT**: keep telemetry optional and redact at event creation. Measure disabled-path overhead and dropped-event counts before adopting exporters. |

`ADAPT` entries are design proposals, not claims that the future subsystem is
already complete. Expected values above are measurement targets; no benchmark
results are inferred from upstream source.

## Source snapshots and license observations

| Project | Commit SHA | License observed at snapshot |
|---|---|---|
| OpenAI Codex | `3c28c555029ab000edf36d954e75ff9ca45fff07` | Apache-2.0 |
| OpenHands | `484c5984b6c58ddf3ba132a4c525bb4356ebcbe0` | MIT |
| OpenCode | `aca7662f2013f0d5b35903e92aa25a2e4b261577` | MIT |
| Goose | `0edbcaf949fb50e480ad13c2231d2d7c98434a4f` | Apache-2.0 |
| Pi monorepo | `ab1208ca0e728436edace8c2aaea52f23a612e64` | MIT |
| Aider | `5dc9490bb35f9729ef2c95d00a19ccd30c26339c` | Apache-2.0 |
| SWE-agent | `3ea751c087f32b16e039a2233dd6eefecef325d5` | MIT |
| Temporal | `59405d8c22e477dca4f252e1052f707a1c2fd319` | MIT |
| Tokio | `c0187b1b035d88c25f42d1fc3e60011791ad8196` | MIT |
| Wasmtime | `5f6e3f4dd119dc4e0fcc6dc3858da70fc8c78cd1` | Apache-2.0 WITH LLVM-exception (workspace license) |
| MCP Rust SDK | `64dcfe7ca0ced60b010613888101f01bbfc8cf04` | Mixed: newer contributions Apache-2.0; some legacy code MIT; non-spec docs CC-BY-4.0 |
| Kubernetes | `b63bb470f728d1215ebf2aa9c11c91ca3cdcd210` | Apache-2.0 |
| Terraform | `ff79b3b490ca06ec4acc0003212f46a0e89c9008` | Business Source License 1.1 (not OSI open source for these releases) |
| OpenTelemetry Rust | `6adb6de08d0d65f2e3199efb0758d20e1675c536` | Apache-2.0 |
| ripgrep | `3e85c6c148fdce38a99ceeb9d2780dc7b03b4a4f` | MIT; repository also includes Unlicense option for portions/alternative grant |

Claude Code source is not publicly available at the requested GitHub URL, so
there is no source clone or commit SHA to report. Its cited material below is
public product/research writing and is not treated as source-code evidence.

## MCP transport decision (source-verified 2026-12-15)

| Aspect | Evidence |
|---|---|
| Reference source | MCP Rust SDK (`rmcp`) clone at `~/.codex/research/axvora-harness/rust-sdk`, HEAD `64dcfe7` (v3.15.0). `InitializeRequestParams`/`InitializeResult` in `crates/rmcp/src/model.rs:1296/1342`, `ServerCapabilities` in `crates/rmcp/src/model/capabilities.rs:238`, protocol versions `2025-11-25`/`2025-06-18`/`2025-03-26` in `model.rs:170-172`. |
| License | Mixed: new code Apache-2.0, legacy contributions MIT (per-file relicensing; see clone `LICENSE`). Dependency use via crates.io is license-compatible; vendoring would need per-file provenance. |
| Capability model | MCP capabilities are feature-presence objects (`tools`, `resources`, `prompts`, `logging`, `completions`, `experimental`) plus an open `extensions` map — not AXVORA's capability set. Mapping is partial and must be conservative (e.g. `resources` ≠ filesystem access). |
| Dependency footprint | `rmcp` is tokio/async-based (`tokio`, `async-trait`, transport modules for stdio/HTTP/WS). AXVORA core is synchronous and dependency-light; importing `rmcp` would pull an async runtime into the core. |
| Decision | **REJECT** `rmcp` as a core dependency. **ADOPT** wire-level mapping behind the optional `mcp` Cargo feature (`src/mcp.rs`, no new dependencies): `tools`→`ToolCalling`, `io.modelcontextprotocol/tasks` extension→`Checkpointing`, `axvora/<capability>` extensions→parsed capabilities; unsupported protocol versions are explicit errors. Same negotiation contract tests run against the mapping. |
| Rejected alternatives | Full `rmcp` client/server (footprint, async boundary); silent protocol downgrade (violates fail-explicit negotiation); mapping `resources`→`FilesystemAccess` (over-claims authority). |
| Required validation | Feature-matrix CI must build/test `--features mcp`. Wire dispatch extended beyond initialize (`ping`, `tools/list`, notifications — `handle_mcp_message`) and exercised over real stdio subprocesses against the Python reference server (`tests/fixtures/mcp_server.py`) including client-side `negotiate_initialize_result`. **SDK interop evidence**: the rmcp conformance server (v3.15.0) was built and run over Streamable HTTP in Docker; its real `InitializeResult` (2025-06-18, tools/tasks/skills extensions) and `tools/list` (35 tools) payloads are captured in `tests/fixtures/rmcp_*.json` and asserted through our parser/negotiator. **Live HTTP interop verified**: the sync Streamable-HTTP client behind feature `mcp-http` (`src/mcp_http.rs`, ureq, loopback-only) completes initialize→session→`notifications/initialized`→`tools/list` against the running conformance server in Docker (`mcp_http_initialize_negotiates_and_lists_tools`; bogus-URL negative control fails at transport). Server→client streaming is consumed via bounded `poll_stream(window)` GET polls (single bounded read; partial SSE frames dropped, keep-alive blocks skipped) — verified live against the conformance server (200 `text/event-stream` with immediate keep-alive; poll returns promptly). `tools/call` is implemented both ways: the wire adapter executes two built-in side-effect-free tools (`axvora_echo`, `axvora_capabilities`), and the HTTP client calls the SDK server's `test_simple_text` tool live (result content + `isError:false` asserted). |

## ACP transport decision (source-verified 2026-12-15)

| Aspect | Evidence |
|---|---|
| Reference source | Agent Client Protocol Rust SDK clone at `~/.codex/research/axvora-harness/acp-rust-sdk`, HEAD `dd927ca`. Wire schema comes from the pinned external crate `agent-client-protocol-schema =1.25.0` (re-exported in `src/agent-client-protocol/src/schema/mod.rs:203`); v1 capability builder shapes in `src/agent-client-protocol-test/src/testy/v1.rs:258` (`loadSession`, `promptCapabilities{image,audio,embeddedContext}`, `mcpCapabilities{http}`, `sessionCapabilities{list,delete,resume,close,additionalDirectories}`). Unsupported-version error code `-32022` (`src/agent-client-protocol/src/error.rs:219`). |
| License | Apache-2.0 (clone `LICENSE`). |
| Dependency footprint | SDK is tokio/async (`tokio`, `tokio-util`, axum/tungstenite transports in workspace Cargo.toml) — same rejection rationale as `rmcp`. |
| Decision | **REJECT** SDK dependency in core. **ADOPT** wire-level v1 mapping behind feature `acp` (`src/acp.rs`, no new dependencies): `loadSession`/`resume`→`SessionRecovery`, `promptCapabilities.image|audio`→`MultimodalInput`; `embeddedContext`, `mcpCapabilities`, list/delete/close deliberately unmapped (no AXVORA equivalent / would over-claim). Unsupported `protocolVersion != 1` is an explicit `-32022` error. |
| Required validation | `--features acp` in the feature matrix. Session lifecycle framing (`session/new`, `session/load`, `session/prompt`, `session/cancel`) implemented in `AcpAgent` and exercised over real stdio against the Python reference agent (`tests/fixtures/acp_agent.py`) including client-side negotiation. **SDK interop evidence**: the official `testy` agent binary (SDK HEAD `dd927ca`, built in Docker) was driven over stdio by our transport+negotiator — initialize capability negotiation, `session/new`, `session/prompt` (with `session/update` notification draining), and `session/load` all succeeded (`acp_testy_interop_initialize_and_session`, gated on `AXVORA_ACP_TESTY_BIN`; negative control with a bogus path fails at spawn). Our own `AcpAgent` is served by a real stdio binary (`axvora-acp-agent`, feature `acp`) with bounded deterministic prompt execution: text blocks are echoed as an `agent_message_chunk` `session/update` notification before the `end_turn` result (cancelled sessions answer `cancelled` with no chunk). The SDK's YOLO one-shot client completed initialize→session/new→prompt against it in Docker and deserialized the chunk (`axvora-echo: What is 2+2?`) with `EndTurn`, exit 0 — bidirectional SDK interop including execution streaming. LLM/agent work behind prompts remains the embedding application's responsibility. |

## Publications and current documentation

- OpenAI, [Harness engineering](https://openai.com/index/harness-engineering/):
  repository maps and versioned, checkable engineering context; vendor-reported
  practice, not a controlled benchmark.
- OpenAI, [Inside the Codex sandbox](https://openai.com/index/inside-the-codex-sandbox/):
  OS-level filesystem/network limits and usability tradeoffs; use as threat-model
  input, not a guarantee about AXVORA isolation.
- OpenAI, [Unlocking the Codex harness](https://openai.com/index/unlocking-the-codex-harness/):
  persistent threads and a policy-consistent runtime boundary.
- Anthropic, [Effective harnesses for long-running agents](https://www.anthropic.com/research/effective-harnesses-for-long-running-agents):
  initializer plus incremental work sessions with persisted artifacts.
- Anthropic, [Harness design for long-running apps](https://www.anthropic.com/research/harness-design-long-running-apps):
  staged planning/build/QA and explicit evaluation loops.
- Anthropic, [Effective context engineering](https://www.anthropic.com/research/effective-context-engineering-for-ai-agents):
  selective retrieval, progressive disclosure, compaction, and durable notes;
  reported performance discussion is qualitative here, not imported as a local
  performance estimate.
- Anthropic, [Writing effective tools for AI agents](https://www.anthropic.com/research/writing-tools-for-agents):
  small, purposeful tools and high-signal outputs.
- Jimenez et al., [SWE-agent: Agent-Computer Interfaces Enable Automated Software Engineering](https://arxiv.org/abs/2405.15793), 2024: interface design affects task performance; benchmark results are dataset/model-specific and not directly comparable to AXVORA.
- Model Context Protocol, [2025-11-25 lifecycle specification](https://github.com/modelcontextprotocol/modelcontextprotocol/blob/main/docs/specification/2025-11-25/basic/lifecycle.mdx): protocol version and capability negotiation. A newer 2026-07-28 specification is also published; AXVORA v1 intentionally avoids binding its core wire contract to an MCP version.

