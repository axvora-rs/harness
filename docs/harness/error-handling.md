# Error handling review

Scope: every `map_err(|_| ...)` in `tools/harness/src` (34 sites at review
time), plus the duplicated `default_true` serde helpers.

## Policy

1. Never attach raw provider, plugin, model, or credential output to an error.
2. Preserve the cause when it is local, non-sensitive, and the error type can
   carry it as `#[source]`.
3. Use a bounded sentinel only when (a) the cause is untrusted input, or (b)
   the error type is a small `Copy` class whose public contract is a stable
   machine-readable code rather than a diagnostic payload.

## Findings by category

### Deliberate redaction at an untrusted boundary (keep)

| Area | Sites | Why |
| --- | --- | --- |
| `inference/` response reads and JSON parsing | 7 | Provider body is untrusted and may echo prompts or credentials. |
| `decision/` response parsing | 4 | Same boundary; model output is data, never authority. |
| `mcp_http.rs` | 3 | Remote MCP response bytes must not leak into errors. |
| `plugin_stdio.rs` | 5 | Plugin output and filesystem details cross a sandbox boundary. |
| `opencode/events.rs` | 2 | CLI event stream is untrusted. |
| `agents/discovery.rs` | 3 | Runtime/model output parsing. |
| `sandbox.rs` canonicalization | 1 | The rejected path is attacker-controlled. |
| `cli/plugin.rs` unknown capability | 1 | The bounded message already names the capability. |
| `subprocess.rs` poisoned lock | 1 | A fixed message is the only safe mapping. |

### Local, non-sensitive cause discarded (accepted tradeoff)

| Area | Sites | Cause |
| --- | --- | --- |
| `inference/` request serialization | 2 | `serde_json` on our own typed request. |
| `decision/` request serialization | 3 | Same. |
| `opencode/environment.rs` clock | 1 | `SystemTimeError` before the Unix epoch. |
| `agents/opencode_runtime.rs` discovery | 1 | Already carries the bounded `"agents"` label. |

These error enums are `Copy` and are matched by callers and tests on stable
variants. Carrying a `serde_json::Error` would make them non-`Copy`, widen
every public match, and expose serializer internals for no operational gain:
the bounded code identifies the failed operation, and the input is our own
typed value. Revisit only if a caller needs the source chain.

## `default_true`

Three copies existed (`model/agents.rs`, `model/learning.rs`,
`model/config.rs`). They are consolidated into one `model::default_true`.
`context/config` keeps its own copy: sharing a serde default across `model`
and `context` would couple two unrelated layers for one line of code.

## Verification

- `cargo clippy --workspace --all-targets --all-features -- -D warnings`
- `cargo test --workspace --all-features`
- `cargo test --workspace` (default)
