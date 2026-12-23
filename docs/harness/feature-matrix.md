# Feature isolation

The harness core and deterministic task workflows build with no provider feature
enabled. Provider-specific HTTP clients remain optional behind Cargo features:

| Feature | Enables |
| --- | --- |
| `ollama` | Optional local inference and decision clients |
| `unsloth` | Optional OpenAI-compatible local inference and decision clients |
| `mcp` | Wire-level MCP `initialize` capability mapping (no new dependencies) |
| `sandbox-landlock` | Linux Landlock sandbox for spawned plugins (`landlock` crate, Linux only) |
| `acp` | Wire-level ACP v1 `initialize` capability mapping (no new dependencies) |
| `mcp-http` | Synchronous Streamable-HTTP MCP client (loopback only, `ureq`) |

The agent runtime orchestration (`agents`) is part of the core build: it adds
no Cargo feature and no dependency. It is separate from the optional inference
providers.

Both features may be enabled together. The OpenCode process adapter is
provider-neutral and validates its configured loopback endpoint through a small
core utility; it does not import the optional decision module. Unsupported
provider capabilities return explicit errors at the adapter boundary.

The `Feature matrix` CI workflow checks the no-feature build, each provider,
their combination, and all features with tests, Clippy, and documentation.
Node-based plugin conformance tests are an external prerequisite, like a
database. Locally they print `SKIPPED` and return when Node is absent. CI
installs Node >= 23 (the fixtures use type stripping) and sets
`HARNESS_REQUIRE_EXTERNALS=1`, which turns a missing runtime, or an unavailable
plugin sandbox, into a test failure: a skipped mandatory integration test is
never reported as a pass.

Run the same configurations locally with `cargo test --no-default-features`,
`cargo test --no-default-features --features ollama`,
`cargo test --no-default-features --features unsloth`,
`cargo test --no-default-features --features ollama,unsloth`, and
`cargo test --all-features`.
