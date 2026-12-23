# Changelog

All notable changes to this project are documented here.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Release target

- `0.2.1` - Stabilization & Hardening (supersedes the unpublished `0.0.2`).

### Added

- Provider-neutral agent runtime orchestration (`axvora_harness::agents`):
  a minimal `AgentRuntime` executor contract, capability manifests, bounded
  CLI discovery, configuration-driven runtime/agent/model registry,
  deterministic explainable routing with data-classification and provider
  authorization, recorded executions with concurrency limits and cooperative
  cancellation, and `agent` CLI subcommands. OpenCode remains one adapter;
  inference providers are not agent runtimes. Explicit external provider
  authorization was added to the OpenCode adapter without weakening the
  local-only policies.
- Goal execution now invokes adaptive capability routing: each ready task is
  routed through the existing `routing::Router` over reviewed skills and a
  configured MCP inventory, and the resulting bounded bundle is translated
  once into a `TaskScope` threaded through `RunOptions` and `ExecutionRequest`
  into the OpenCode adapter. Routing failures, missing inventory, and routed
  resources without concrete definitions fail closed. Skill-lock entries can
  declare dependencies and required tools, and prompt records persist bounded
  routing provenance.
- Architecture fitness functions (`tests/architecture.rs`): a file-length
  ratchet, module-cycle detection, dependency-direction rules, and a check
  that the data model depends on no state or transport layer.
- Mandatory-external gating for Node conformance tests
  (`HARNESS_REQUIRE_EXTERNALS`) and a Node-enabled CI job, so a skipped
  mandatory integration test can never be reported as a pass.
- Contract Hub reference application: authenticated HTTP API, SQLite
  persistence with versioned migrations, a domain-event outbox,
  health/readiness/metrics endpoints, structured logging, and graceful
  shutdown.

### Changed

- Split `inference` into client, configuration, wire model, and error modules;
  the largest is 375 lines.

### Changed

- Coordinated workspace version bump to `0.0.2` (superseded by the `0.2.1` stabilization release) (`b10fa23`)
- Version policy: `0.0.1 -> 0.0.2 -> 0.2.1` is authoritative; the crates.io `0.1.0`/`0.2.0` artifacts are premature and preserved, never yanked.

## [0.0.1] - 2026-12-19

### Added

- Initial `0.0.1` release.
- Packages: `axvora-harness`.
- Initial commit (`3416250`).

### Changed

- Rename default branch from main to master (`0ec9a83`).

## Published crates.io artifacts (no matching tag)

- `0.1.0` - published 2026-12-06.
- `0.2.0` - published 2026-12-16.

These artifacts predate the corrected version policy. No `v0.1.0` or `v0.2.0` tag exists in this repository, and they are preserved for transparency - never yanked or deleted without explicit maintainer authorization. Their archive `.cargo_vcs_info.json` commits do not exist in this history (see `release/historical-archives.json`).

[Unreleased]: https://github.com/axvora-rs/harness/compare/v0.0.1...HEAD
[0.0.1]: https://github.com/axvora-rs/harness/releases/tag/v0.0.1
