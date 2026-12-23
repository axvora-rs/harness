# Versioned extension contracts

AXVORA integrations must depend on stable runtime contracts. The deterministic
core must not import a model provider, external agent, tool server, or execution
backend. Provider-specific code remains behind adapters and optional Cargo
features.

## Capability manifest v1

`axvora_harness::contracts` defines a serialized `CapabilityManifest` with a
versioned contract number and an ordered set of provider-neutral capabilities.
The OpenCode adapter advertises its supported capabilities through this
manifest while retaining its existing metadata fields for API compatibility.
The manifest wire format uses stable `snake_case` names and deterministic
ordering. A consumer must call `negotiate` before relying on requested
capabilities. Unknown contract versions and missing capabilities are explicit
errors; callers must not silently assume support.

```rust
use axvora_harness::contracts::{Capability, CapabilityManifest};

let manifest = CapabilityManifest::new([
    Capability::Cancellation,
    Capability::SessionRecovery,
]);
manifest.negotiate([Capability::Cancellation])?;
```

The manifest describes declared functionality; it does not grant permissions.
The policy engine remains authoritative for filesystem, network, process, and
approval decisions. External responses and declarations are untrusted input.
Fallback selection must be explicit, observable, and separately authorized.

## Agent runtime contract

`axvora_harness::agents::runtime::AgentRuntime` is the minimal executor
contract: descriptor and health, optional native model/agent discovery,
`plan` (validated, redacted structured arguments), and `launch` (a supervised
`RunningExecution` with poll, wait, and cancel). Adapters that do not support a
capability return an explicit error. OpenCode implements it in
`agents/opencode_runtime.rs`. See [agent runtimes](agent-runtime.md).

## Boundary and evolution rules

- Keep the core usable with `--no-default-features`; adapters are optional.
- Use serialized, versioned protocols for cross-process or cross-language
  extensions. Do not expose a Rust dynamic-library ABI as a public contract.
- Reject unsupported required capabilities before execution; do not silently
  degrade a requested guarantee.
- Evolve capability names additively. A meaning change requires a new
  contract version or a new capability.
- Validate all manifest fields at the receiving boundary. The current v1
  contract validates version and required capabilities; it is not yet a full
  plugin identity, permission, resource-limit, or process-isolation protocol.

## JSON-RPC negotiation fixture

`axvora_harness::contracts::handle_contract_request` is the transport-agnostic
JSON-RPC 2.0 handler for method `axvora.negotiate`: it takes one request line
and returns one response line, so stdio, socket, and test transports share the
same semantics without binding the core to a transport crate. Error codes:
`-32700` parse error (id `null`), `-32600` invalid request, `-32601` method not
found, `-32602` invalid params, `-32001` unsupported contract version,
`-32002` missing required capabilities. A malformed line never panics and does
not affect subsequent requests on the same stream.

The first concrete transport is stdio subprocess:
`axvora_harness::plugin_stdio::StdioPlugin` spawns an external process
(line-delimited JSON-RPC on stdin/stdout, stderr discarded, bounded response
wait, kill+reap on timeout/error/drop so no orphans remain). The reference
plugin `tools/harness/tests/fixtures/python_plugin.py` implements the same
negotiation semantics in Python and is exercised by integration tests covering
successful negotiation, version/capability rejection with stream reuse,
hanging-plugin timeout, and malformed replies. The TypeScript/Node reference
plugin `tools/harness/tests/fixtures/typescript_plugin.ts` (erasable syntax,
runs on Node >= 23 without a build step) implements identical semantics —
including error codes and sorted negotiation results — and passes the same
integration and CLI contract tests. Capability declarations still
grant no permissions — the policy engine stays authoritative for any
invocation.

## Current coverage

Unit tests cover capability acceptance and rejection, unsupported contract
versions, stable JSON serialization, and the JSON-RPC fixture (negotiation,
version/capability rejection, unknown method, and malformed-line isolation).
OpenCode adapter tests verify the manifest against the capabilities the
adapter already reports. The CI feature matrix compiles and tests this core
contract with no features and each optional integration combination.

## Plugin admission policy

`axvora_harness::plugin_policy::PluginPolicy` gates plugin spawns before any
process starts (`StdioPlugin::spawn_with_policy`): the program must resolve
(PATH lookup for bare names, canonicalization otherwise) to an allowlisted
binary, and the manifest presented for negotiation must advertise every
policy-required capability. Deny by default — empty allowlist admits nothing,
unresolvable programs are denied, capability mismatches fail closed.
Integration tests prove denied plugins never start (marker-file absence).
The gate decides admission only; it is not a sandbox for a running plugin —
filesystem/network isolation remains the execution backend's duty.

It is wired into the CLI (stateless: no `.harness` state is opened):

```sh
axvora-harness --json plugin negotiate python3 \
  --arg tools/harness/tests/fixtures/python_plugin.py \
  --allow python3 \
  --capability cancellation --require cancellation
# {"status":"negotiated","contract_version":1,"negotiated":["cancellation"]}
```

Denials exit with code 4 (refused) before any process starts; unknown
capability names exit with code 2 (usage). Symlinked programs are resolved
to their canonical target for the allowlist comparison.

