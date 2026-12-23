# Harness architecture

The AXVORA harness is a small, file-based engineering system. Its default
build has no LLM dependency and no service to operate: a Rust CLI
(`axvora-harness`) reads and writes documents under `.harness/`, executes
quality gates, and records immutable verification evidence. The opt-in `ollama`
or `unsloth` feature adds direct, bounded access to local decision and inference
APIs; provider selection happens in client configuration and never changes the
shared request/response types.

## Logical components and their implementation

| Component | Implementation |
|---|---|
| Task Orchestrator | `tasks/`, `graph.rs` |
| Requirements Registry | `.harness/requirements.toml`, `model/` |
| Capability Discovery | `capability/`, `.harness/capabilities.toml` |
| Capability Verification | `capability/verify.rs`, Cargo metadata and crate source |
| Specification Engine | `spec/` (parse, validate, plan, task bundles, merge) |
| Recipe Engine | `recipe/`, `.harness/recipes.toml`, template rendering |
| Topology Validator | `topology/`, `.harness/topology.toml` |
| Persistent State Engine | `.harness/{tasks,state,blockers}.json`, `store/` (lock, write-ahead snapshot journal, recovery) |
| Context Engine | `context/` |
| Skill Router | `.harness/skill-lock.json`, `context::route` |
| Execution Engine | `gates.rs`, `subprocess.rs` (bounded subprocess execution) |
| Quality Gate Engine | `.harness/quality-gates.toml`, `gates.rs`, `tasks/verify.rs` |
| Architecture Validator | optional project-defined `architecture` gate |
| Security Validator | gates `deny`, `audit`, `security-scan`, `host-security-tests` |
| Evidence Store | `.harness/evidence/`, `evidence.rs` |
| Review Engine | `review.rs`, with optional project-specific reviewer prompts |
| Evaluation Framework | `evaluate/`, `tools/harness/tests/harness.rs` |
| Optional local model APIs | `decision/`, `inference/` (`ollama` or `unsloth` feature) |
| Agent Runtime, Routing, Execution | `agents/` (OpenCode adapter, registry, deterministic routing, execution records) |
| Learning Engine | `learning/`, `.harness/learning/` |
| Session Recovery | `store/` (leases, backups), `handoff.rs` |
| Continuous Improvement | `.harness/lessons.json`, `.harness/blockers.json` |

## Data flow

```text
requirements.toml ──sync──▶ tasks.json ──start──▶ lease + session
                                   │
                                   ▼
                          context bundle ──▶ agent or human
                                   │
                                   ▼
                          gates ──▶ evidence/*.json ──▶ verify
                                   │
                                   ▼
                          state.json + handoff.md
```

## Design decisions

- **One source of truth.** Requirements are approved specification; task state is
  runtime state; evidence is proof. Progress reports are derived, never stored
  twice.
- **Evidence over claims.** Verification recomputes a source fingerprint and
  requires fresh passing evidence at the required level.
- **Fail closed.** Missing gates, unknown requirements, stale evidence, and
  corrupted state produce errors or explicit recovery warnings, never silent
  success.
- **Bounded execution.** Gates have timeouts; tasks have attempt budgets; sessions
  have completion budgets; leases expire.
- **Portable.** State lives in the repository, so Codex, OpenCode, CI, and a human
  share one record.
- **Structure is tested, not just reviewed.** `tests/architecture.rs` enforces a
  file-length ratchet (400 lines, with an explicit list that may only shrink),
  acyclic top-level module dependencies, and dependency direction: core
  capabilities never depend on the CLI or provider process adapters, and the
  data model depends on no state or transport layer.

## Repository layout

```text
.agents/
  policies/     trusted harness policy
  prompts/      role prompts (implementer, reviewer, evaluator)
  skills/       project skills
.harness/
  config.toml   execution limits and agent adapters
  requirements.toml
  quality-gates.toml
  skill-lock.json
  tasks.json  state.json  blockers.json  lessons.json  handoff.md
  evidence/     immutable verification records
  evaluations/  evaluation reports
tools/harness/  the Rust engine and its tests
docs/harness/   this documentation
```

Task leases and dependency checks coordinate owners through the shared
repository state. Snapshot changes are journaled and recovered before reads,
so interrupted updates cannot expose a permanently mixed task/state/blocker
snapshot. A local stale lock is reclaimed only after its owner process exits;
remote-host leases remain bounded by the configured stale timeout.

Evidence fingerprints include declared implementation inputs and the resolved
Cargo dependency closure for their owning packages. A source change in a local
path dependency invalidates dependent evidence; unrelated package source or
lockfile changes do not. Use `source_dependencies` in a requirement when
shared non-Cargo source files affect the implementation.

Task lifecycle status tracks implementation progress. The separate
`verification_status` records `COMPONENT_VERIFIED`, `WORKSPACE_VERIFIED`,
`INTEGRATION_BLOCKED`, `FAILED`, or `RELEASE_VERIFIED`. Component success is
retained when an unrelated workspace gate fails; mandatory workspace gates
must also pass for release readiness.
