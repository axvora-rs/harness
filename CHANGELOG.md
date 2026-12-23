# Changelog

All notable changes to this project are documented here.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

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

## [0.0.1] - 2026-12-19

### Added

- Initial `0.0.1` release.
- Packages: `axvora-harness`.

[0.0.1]: https://github.com/axvora-rs/harness/releases/tag/v0.0.1
