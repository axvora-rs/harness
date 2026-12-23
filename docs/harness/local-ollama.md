# Local Ollama and Unsloth support

The optional `ollama` and `unsloth` Cargo features expose the same provider-
neutral decision and inference clients. Select a backend, endpoint, API key,
timeout, response limit, and model aliases in configuration; application code
uses the same request and response types. The default build stays independent
of HTTP and model services.

Enable it with:

```sh
cargo install --path tools/harness --features unsloth
cargo test -p axvora-harness --features unsloth
```

## Available APIs

`DecisionClient` calls Ollama's `POST /v1/systemone` with typed `choice`, `noul`,
and `score` questions. It validates response keys, kinds, probability maps,
confidence values, and agreement between choices/scores and their probability
distributions before returning a result. Confidence is a bounded model indicator,
not calibrated correctness probability; Ollama's implementation varies its
formula by model encoding. Choice results must select the highest probability,
and score values must match the probability-weighted criterion index. The local
choice cap is 255, while the actual supported count depends on the selected
model. Decision output is data; it cannot grant permissions or bypass
deterministic policy.

`DecisionPolicy` classifies a validated response per question as decided,
abstained, or escalated, using configurable confidence and probability-margin
thresholds. A `noul` answer has no provider confidence, so only its distance
from an even split is compared. `DecisionRouter` applies the resolution order
deterministic rules, revalidated cache, decision model, escalation, abstention
with injected stages; it owns no provider, storage, or authorization, and only
decided model answers are cached. Confidence is advisory: a policy outcome
never authorizes an action or replaces calibration.

`VerifiedCache` binds each entry to its project scope, decision model, policy
revision, request fingerprint, creation time, and response integrity. Entries
from another scope or revision, stale entries, and modified records are never
reused. The advisory consumers (`skill_applicability_request`,
`context_relevance_request`, `learning_evaluation_request`) build bounded,
metadata-only requests for the context, skill, and learning engines; their
answers never load a skill, replace exact identifier/path/graph/lexical
retrieval, or approve knowledge.

`InferenceClient` supports these shared operations:

| Method | Native endpoint | Returned information |
|---|---|---|
| `show` | `POST /api/show` | Model capabilities, license, requirements, and metadata |
| `chat` | `POST /api/chat` | One bounded, non-streaming response and usage metadata |
| `generate` | `POST /api/generate` | One bounded, non-streaming completion and usage metadata |
| `embed` | `POST /api/embed` | Embedding vectors and prompt usage |
| `running_models` | `GET /api/ps` | Loaded models and runtime-reported memory/context |

With `InferenceBackend::Unsloth`, chat and generate use the OpenAI-compatible
`/v1/chat/completions` route, and embed uses `/v1/embeddings`. `show` uses
`/v1/models`. `running_models` has no equivalent and returns the typed
`UnsupportedCapability` error. Unsloth decisions use structured chat output and
validate it against the same typed decision request; their confidence is marked
`ModelReported`, while Ollama System One confidence is `Native`.

Example, using the `unsloth` Cargo feature and the same request types:

```rust,no_run
use axvora_harness::inference::{
    GenerateRequest, GenerationOptions, InferenceBackend, InferenceClient,
    InferenceConfig,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = InferenceClient::new(
        InferenceConfig::default()
            .with_backend(InferenceBackend::Unsloth)
            .with_endpoint("http://127.0.0.1:30000")
            .with_model_mapping("assistant", "unsloth/llama-3.1-8b"),
    )?;
    let response = client.generate(&GenerateRequest {
        model: "assistant".to_owned(),
        prompt: "Summarize this approved public example.".to_owned(),
        options: GenerationOptions {
            num_predict: 128,
            temperature: Some(0.0),
        },
        stream: false,
    })?;
    println!("{} tokens generated", response.eval_count.unwrap_or_default());
    Ok(())
}
```

## Defaults and limits

- Both clients default to `http://127.0.0.1:11434`; configuration accepts only
  numeric IPv4/IPv6 loopback HTTP URLs. Environment proxies are disabled and
  redirects are not followed.
- Requests have whole-operation deadlines. The decision client defaults to 30
  seconds; inference defaults to 60 seconds. Both cap the timeout at 10 minutes.
- The decision request body is capped at 64 KiB, with up to 64 questions. Its
  response body defaults to 1 MiB and cannot exceed 8 MiB.
- Choice criteria are capped at 26 to match the published Laya/System One model
  limit; the server or selected model may impose stricter limits.
- Inference requests are capped at 2 MiB. Responses default to 8 MiB and can be
  configured up to 32 MiB. Generation requests require an output-token limit
  from 1 to 32,768; chat is capped at 128 messages and embeddings at 32 inputs.
- Streaming is not exposed yet. Chat and generate always request a single JSON
  response. Embedding requests explicitly set `truncate: false` so the server
  must reject an over-context input instead of silently shortening it.
- The API is synchronous. Cancellation of an in-flight HTTP call is not
  supported; the configured timeout is its upper bound.
- Context length is tag-specific. Ollama's current model catalog lists
  `laya:latest` at 8K, `laya:421m-typed-decisions-mlx-fp16` at 1K, and
  `laya:421m-english-mlx-fp16` at 512 tokens; Strands Decider is listed at 4K
  and Nimble v3 at 32K. Check the selected tag's actual runtime metadata with
  `show` and `running_models`; do not infer capacity from the family name. The
  64 KiB request cap is an HTTP limit, not a token budget. The client does not
  have the model tokenizer, so it cannot pre-count formatted prompt tokens.
  Ollama rejects over-context local decisions instead of truncating them, and
  this client returns that provider failure without fallback. Keep Laya input
  to compact task metadata and record returned `input_tokens` when evaluating
  it. These catalog limits can change with model tags and server versions.
- Ollama lists Strands Decider as Apache 2.0 and publishes a 183/231 result
  with 42.5 ms median and 384.8 ms p95 on an Apple M5 Pro. That is a publisher
  benchmark, not an AXVORA measurement or a head-to-head comparison with Laya.
  No AXVORA routing thresholds are calibrated yet.
- Nimble v3 is listed with a 32K context and CC BY-NC 4.0 license. AXVORA does
  not select it as a default model; using it requires an explicit model choice
  and compliance with its noncommercial terms.

## Data handling and provider limits

Model text, thinking text, embeddings, and decisions are untrusted. Application
authorization, validation, and verification remain deterministic. The clients
reject Ollama Cloud's `:cloud` model tag and do not forward to another provider
when Ollama is unavailable. See Ollama's [Cloud model documentation](https://docs.ollama.com/cloud).

The current checkout's OpenCode model list includes external provider IDs, but
the installed CLI does not expose their pricing or privacy terms. Its configured
`freellmapi` model endpoint returned HTTP 401 to an unauthenticated metadata
request. No OpenCode free model is treated as verified or used for AXVORA data.

## OpenCode local execution

`axvora_harness::opencode::OpenCodeRunner` wraps the installed headless CLI and
parses its JSON event stream. Configure an explicit `ollama/<model>` identifier
and `OpenCodeDataPolicy::LocalOllama`; runner construction rejects missing
policy and external provider IDs. The child receives a clean, allowlisted
environment and an inline configuration that declares only the selected model
and pins it to `127.0.0.1:11434`; MCP servers and project plugins are disabled.
Only the selected `.opencode/agents/<name>.md` profile is copied to a private,
per-run config directory. Its declared model is overridden by the selected
local model. Review the profile's tool permissions; it is not a security
boundary.

Before launch, the adapter checks the standard system-wide OpenCode
configuration directory and, on macOS, global and current-user managed
preferences. Any detected system configuration or an error that prevents
verifying its absence blocks local-only execution. This avoids inheriting
administrator-installed plugins or provider overrides. The check covers the
documented platform locations; it does not inspect arbitrary host launchers or
modified OpenCode builds.

CLI state and resumable sessions live under `.harness/opencode`. Prompt and
output sizes are bounded, runs have an explicit deadline, and JSON usage is
`None` if the CLI does not report it. A nonzero CLI exit is returned as
`OpenCodeResult::success == false`, preserving events and diagnostics for the
caller. Cancellation/drop target the supervised process group. If the host
refuses process-group cleanup, explicit cancellation or timeout returns
`ProcessTreeCleanup`; the adapter escalates to `SIGKILL` and verifies the Unix
process group is empty before reporting cleanup success. Cleanup also attempts
to kill and wait for the direct child. `wait` borrows the process handle so the
caller can retry cancellation, while drop can only make one best-effort cleanup
attempt. External/free OpenCode
providers are not available through this adapter until their pricing, usage
conditions, and privacy terms are verified.

Example:

```rust,no_run
use axvora_harness::opencode::{
    OpenCodeConfig, OpenCodeDataPolicy, OpenCodeRunner,
};

fn run_local_review() -> Result<(), Box<dyn std::error::Error>> {
    let runner = OpenCodeRunner::new(
        OpenCodeConfig::default()
            .with_project_root(".")
            .with_model("ollama/lfm2.5:8b")
            .with_data_policy(OpenCodeDataPolicy::LocalOllama)
            .with_agent("rust-reviewer"),
    )?;
    let mut process = runner.spawn("Review the changed Rust files.")?;
    let result = process.wait()?;
    if !result.success {
        eprintln!("OpenCode exited with {:?}", result.exit_code);
        // Review result.stderr before logging or displaying it.
    }
    Ok(())
}
```

Do not include `nimble-v3` in a commercially usable default. Its publisher
license is CC BY-NC 4.0 even though local model metadata may report a different
license string; verify licenses from the publisher. No model is selected by
default by this feature.

## Verification status

The HTTP contracts have mock-server tests. In the current local runtime, the
live `show`, `chat`, and `generate` calls succeeded, but a later live
`/api/embed` call returned HTTP 500 (`Compute error.`) from Ollama for the
installed `qwen3-embedding:4b` model. A prior direct `/api/embed` request
succeeded. Treat embedding provider conformance as unverified until repeated
live runs pass; the client reports the HTTP status without exposing the
provider's raw error body.

For live checks on a machine with the named models installed, run:

```sh
cargo test -p axvora-harness --features ollama --test inference \
  ollama_live_native_endpoints_smoke -- --ignored --nocapture
```

Current endpoint schemas: [Ollama API](https://docs.ollama.com/api),
[System One](https://docs.ollama.com/api/systemone), its
[encoding-specific implementation](https://github.com/ollama/ollama/blob/main/decision/systemone.go),
[Laya model limits](https://ollama.com/library/laya),
and [Strands Decider](https://ollama.com/library/strands-decider).
