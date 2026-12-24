# Harness documentation

| Field | Value |
|---|---|
| Repository | `harness` (capability layer) |
| Profile | AI-native |
| Standard | AXVORA documentation architecture, coordinator layer |
| Repository entry point | [README.md](../README.md) |
| Discovery entry point | This file (`docs/index.md`) |
| Last reviewed | 2026-12-23 |
| Deviations | None recorded (DA-G4) |

## Profile and why

The harness is assigned the **AI-native** profile (DA-P1). The assignment follows
demonstrated capabilities, not repository size (DA-P3): the harness discovers
and routes agent runtimes, assembles bounded context for agents, records
evaluation evidence, accumulates human-approved learning, and retrieves over a
repository knowledge graph. The profile adds the Advanced baseline requirements
plus agent-model concepts, protocol contracts, evaluation records, a glossary
surface, and context-engineering guidance.

## Authority

Documentation layers keep their ownership (DA-O1). Within this repository:

- **Runtime behavior** is authoritative in the source under `tools/harness/src`
  and the tests under `tools/harness/tests` (DA-K3).
- **Required behavior** is stated by the harness documents for specifications,
  requirements, and extension contracts.
- **Current status** is recorded in [implementation-status.md](implementation-status.md)
  as actual state, not roadmap (DA-I4).
- **Threats and controls** are owned by the security section.
- **Dated research snapshots** remain evidence, not evergreen guarantees
  (DA-K5).

## Routes by reader need

The complete document catalog, grouped by reader need, is in
[harness/index.md](harness/index.md). Start with the entry point for your task:

| Reader need | Entry point |
|---|---|
| Orientation and architecture | [harness/architecture.md](harness/architecture.md) |
| Agent runtime, memory, and adapters | [harness/agent-runtime.md](harness/agent-runtime.md) |
| Context engineering and budgets | [harness/context-engineering.md](harness/context-engineering.md) |
| Collaboration and topology | [harness/collaboration.md](harness/collaboration.md) |
| Learning, evaluation, and benchmarks | [harness/learning.md](harness/learning.md) |
| Configuration, specifications, and recipes | [harness/configuration.md](harness/configuration.md) |
| Goals and research | [harness/goals.md](harness/goals.md) |
| Security, errors, and quality | [security/index.md](security/index.md) |
| Operations, troubleshooting, and recovery | [harness/recovery.md](harness/recovery.md) |
| Implementation and verification status | [implementation-status.md](implementation-status.md) |

## Related repositories

Cross-repository links are absolute, point at the `master` branch, and describe
content that is **unreleased** (DA-N4).

- `axvora` framework (facade, CLI, public contracts):
  [docs/index.md](https://github.com/axvora-rs/axvora/blob/master/docs/index.md) - unreleased.
- `ai` (AI providers, agents, MCP, RAG, tools, embeddings, evaluation):
  [README.md](https://github.com/axvora-rs/ai/blob/master/README.md) - unreleased.
- `runtime` (HTTP runtime, service communication, operations):
  [README.md](https://github.com/axvora-rs/runtime/blob/master/README.md) - unreleased.
- `foundation` (core primitives and shared contracts):
  [README.md](https://github.com/axvora-rs/foundation/blob/master/README.md) - unreleased.

Repository-local policy and disclosure are in [AGENTS.md](../AGENTS.md) and
[SECURITY.md](../SECURITY.md).

## Implementation and verification sources

- Implementation: [tools/harness/src/lib.rs](../tools/harness/src/lib.rs) and the
  package manifest [tools/harness/Cargo.toml](../tools/harness/Cargo.toml).
- Tests: [tools/harness/tests/harness.rs](../tools/harness/tests/harness.rs) and
  the rest of `tools/harness/tests/`.
- Gates and commands: [justfile](../justfile); gate definitions are documented
  in [harness/quality-gates.md](harness/quality-gates.md).
- Feature isolation: [harness/feature-matrix.md](harness/feature-matrix.md).
- Verification evidence model: [harness/evidence.md](harness/evidence.md).

## Known gaps and limitations

- The test suite was not executed during this documentation wave, so
  [implementation-status.md](implementation-status.md) marks no capability
  `verified` (DA-V4).
- Linux sandbox enforcement is documented as container-verified; host-level
  runtime verification is not claimed ([security/threat-model.md](security/threat-model.md)).
- The approved validator checks index presence, empty files, relative links,
  directory links, Markdown heading anchors, and reachability; HTML
  `id`/`name` anchors are not validated (DA-V2).
- Dated research documents may lag the current source.
- Evaluation records marked prepared or blocked are not verification; see
  [harness/agent-experiment.md](harness/agent-experiment.md) and
  [harness/learning-evaluation.md](harness/learning-evaluation.md).

## Release

- [Version policy](version-policy.md) - published baseline `0.2.1`; active engineering train `0.2.2` (coordinator `docs/release/version-policy.md`).
