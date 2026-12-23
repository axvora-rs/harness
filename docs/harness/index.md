# Harness documentation catalog

Purpose: route readers to the harness documents by reader need. The documents
themselves are authoritative for their content; this page does not restate them.

- **Section authority:** architecture, configuration, behavior, constraints,
  integration, and verification guidance for the `harness` repository.
- **Parent index:** [docs/index.md](../index.md).
- **Related sections:** [security](../security/index.md), [implementation status](../implementation-status.md).
- **Implementation sources:** `tools/harness/src/` and `tools/harness/tests/`.
- **Verification sources:** the test suite under `tools/harness/tests/`, the
  [justfile](../../justfile), and [implementation-status.md](../implementation-status.md).

## Orientation and architecture

What the harness is, how it is structured, and which contracts it exposes.

- [Architecture](architecture.md) - components, boundaries, and execution model.
- [Extension contracts](extension-contracts.md) - versioned integration surface.
- [Capability routing](capability-routing.md) - adaptive discovery and routing of the harness inventories into a bounded capability bundle.
- [Feature matrix](feature-matrix.md) - feature isolation and build combinations.

## Agent runtime, memory, and adapters

How agents are discovered, executed, adapted, and given durable memory.

- [Agent runtimes](agent-runtime.md) - discovery, capability routing, execution.
- [Agent adapters](agent-adapters.md) - adapter model and native execution.
- [Agent plugins](agent-plugins.md) - portable OpenCode/Codex packaging, MCP server, hooks, and installation.
- [Agent plugins release evidence](agent-plugins-release.md) - v0.2.1 fingerprint, gate matrix, provenance, and GO/HOLD decision.
- [Agent memory](agent-memory.md) - persistent memory and session compaction.
- [Local Ollama and Unsloth](local-ollama.md) - optional loopback-only providers.

## Context engineering and budgets

How context is selected, ranked, bounded, and optimized.

- [Context engineering](context-engineering.md) - the context engine and its goals.
- [Context budgets](context-budgets.md) - profiles and category token budgets.
- [Token optimization](token-optimization.md) - terminal output reduction and RTK.
- [Retrieval](retrieval.md) - hybrid retrieval and reciprocal rank fusion.
- [Embedding retrieval](embedding-retrieval.md) - optional semantic companion.
- [Knowledge graph](knowledge-graph.md) - Graphify integration and scoped queries.
- [Runtime context profile](runtime-context-profile.md) - observable context levers and routing feasibility.
- [Task-scoped runtime isolation](task-scoped-runtime.md) - bounded per-task OpenCode configuration.

## Collaboration and topology

How concurrent sessions and repositories coordinate, and how deployment shapes
are validated.

- [Collaboration](collaboration.md) - the repository-local collaboration fabric.
- [Collaboration fabric manifest](collaboration-fabric.md) - upstream reuse research.
- [Ecosystem collaboration](ecosystem.md) - coordination across checkouts.
- [Topology](topology.md) - deployment topology validation.

## Learning, evaluation, and benchmarks

How verified work becomes reviewed knowledge, and how outcomes are measured.

- [Learning](learning.md) - the continuous-learning engine.
- [Learning audit](learning-audit.md) - security and architecture audit.
- [Learning evaluation](learning-evaluation.md) - evaluation protocol and status.
- [Evaluations](evaluations.md) - evaluation evidence requirements.
- [Benchmarks](benchmarks.md) - context-engineering measurement.
- [Agent experiment](agent-experiment.md) - coding-agent effectiveness study.
- [Adaptive routing live validation](adaptive-routing-live-validation.md) - gate results, execution-path audit, and A/B plan.

## Configuration, specifications, and recipes

The project-owned inputs the harness reads and the workflows that produce them.

- [Configuration](configuration.md) - `.harness/config.toml` settings.
- [Quickstart](quickstart.md) - build, install, and first run.
- [Recipes](recipes.md) - reusable, version-aware slices.
- [Requirements registry](requirements.md) - approved requirements record.
- [Skill routing](skill-routing.md) - reviewed skill inventory and activation.
- [Specification engine](specification.md) - capability discovery and business specifications.

## Goals and research

Durable objectives, their context assembly, and the research behind them.

- [Goals](goals.md) - the persistent goal engine.
- [Goal context](goal-context.md) - continuation prompt assembly.
- [Goals upstream research](goals-upstream-research.md) - provenance for the goal engine.
- [Runtime research](research.md) - runtime architecture snapshot.
- [Upstream research](upstream-research.md) - reuse candidates and evaluation.

## Security, errors, and quality

Trust boundaries, controls, error discipline, gates, and evidence.

- [Harness security](security.md) - security-sensitive behavior and trust model.
- [Error handling](error-handling.md) - error mapping review.
- [Quality gates](quality-gates.md) - executable gate definitions.
- [Evidence](evidence.md) - accepted proof of verification.
- [Threat model](../security/threat-model.md) - assets, STRIDE threats, residual risks;
  the [security section index](../security/index.md) is the routing page.

## Operations, troubleshooting, and recovery

Running, interrupting, recovering, and diagnosing a harness session.

- [Recovery](recovery.md) - surviving interruption.
- [Troubleshooting](troubleshooting.md) - common failures and fixes.
- [Task lifecycle](task-lifecycle.md) - task states and transitions.
- [Reference journey](reference-journey.md) - end-to-end developer journey.

## Known limitations

- Verification status is recorded in [implementation-status.md](../implementation-status.md);
  tests were not executed during this documentation wave.
- Dated research documents are snapshots, not evergreen guarantees.
- This catalog keeps the existing `harness/` section; splitting it is deferred
  until a navigation problem is demonstrated.
