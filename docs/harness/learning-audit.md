# Learning Subsystem Security and Architecture Audit

Date: 2026-12-23. Scope: `harness/tools/harness/src/learning/**`,
`src/cli/learn/**`, and its integration points in `src/tasks/verify.rs`,
`src/context/task_context.rs`, and `src/handoff.rs`.

## Decision

**GO** for the learning subsystem under the documented local-OS trust
boundary. **HOLD** for any claim of authenticated human approval or measured
developer-productivity improvement. No productivity improvement has been
measured, and approval actor names are asserted labels, not authenticated
identity.

## P0 findings

| Area | Finding | Resolution / evidence |
| --- | --- | --- |
| Approval impersonation | The actor label cannot be authenticated without an identity provider, and a denylist is not identity. | `approve` refuses `agent`/`curator`/`model`/`system`/`auto` as defense in depth (`src/learning/mod.rs:approve`). The trust boundary is the OS account that can write `.harness/learning`; this is documented in `Approval` and `learning.md`. Residual risk accepted only under that local trust model. |
| Evidence ownership | Evidence ids could belong to another task or requirement. | `verify_record` checks task, requirement, zero exit code, and that the recorded command matches the current gate definition (`src/learning/recipes.rs`). |
| Evidence freshness | Evidence could be replayed after source changes. | Validation computes the current requirement fingerprint and rejects stale digests; a cited experience without a source requirement cannot validate (`src/learning/recipes.rs:validate`). |
| Evidence authenticity | Evidence documents are local JSON, not signed. | Freshness plus gate-command matching plus the harness snapshot fingerprint are the available contract. No custom cryptography was invented. |
| Pack integrity vs authenticity | The checksum detects modification but does not prove authorship. | Checksums are computed and verified (`src/learning/pack_integrity.rs`); every validation reports that this is integrity only. Import stages `CANDIDATE`/`STALE`, never `ACTIVE` (`src/learning/pack.rs:import`). |
| Memory/skill poisoning | Learned text could carry instructions or secrets. | Sanitization plus narrow instruction-marker refusal on content, summary, title, skill payloads, recipe payloads, and provenance (`src/learning/provenance.rs:portable_content_is_safe`); retrieval only serves `ACTIVE` knowledge. |
| Payload smuggling | Sanitizing only the artifact body missed skill/recipe sub-payloads. | Candidate skill and recipe fields are bounded and sanitized before fingerprinting and storage (`src/learning/reflect.rs:sanitize_candidate`). |
| Cross-project leakage | Knowledge could move between projects implicitly. | Artifact scope must equal every cited experience's scope; retrieval filters by project; packs export exactly one requested scope and refuse foreign-project artifacts on import (`src/learning/provenance.rs`, `pack.rs:validate_pack`, `retrieval.rs:recall`). |
| Version compatibility | Unversioned or outdated knowledge could be used. | Non-empty applicability versions are mandatory; approval refuses incompatible versions; curator marks incompatible trusted knowledge `STALE`; pack import stages incompatible artifacts `STALE`; migration detects drift. |
| Path traversal | Artifact ids feed history paths. | History ids are reduced to one safe component (`src/learning/store.rs:safe_component`). Skill ids are validated and the resolved parent must stay under the skills tree (`src/learning/skills.rs:ensure_within`). |
| Symlink escape | A skill directory could be a symlink outside the project. | Covered by `skill_apply_refuses_a_symlink_escape`; the file is never written outside the skills root. |
| Concurrent writes | Multiple processes could lose updates. | All learning mutations run under the harness file lock; `concurrent_records_are_serialized_without_lost_updates` passes. Pack import writes once per batch instead of once per artifact. |
| Crash consistency | Atomic writes plus `.bak` recovery cover JSON documents. | `read_doc` restores a corrupt primary from its backup. Residual windows: a crash between a skill file write and its artifact update, or between pack artifact insertion and the ledger append, can require manual review; neither can activate unapproved knowledge. |
| Resource exhaustion | Unbounded lists, packs, or history could grow without limit. | Field/list caps, 16 MiB pack cap, 500-artifact pack cap, store caps, bounded history and skill backups. |
| Feedback manipulation | Self-reported savings could inflate ranking. | Savings are capped at the retrieval context budget; effectiveness is advisory telemetry, not a trust signal. A double-counted savings bug was found and removed. |
| Pins | Pins previously skipped security checks. | Pins now protect only consolidation, ineffective/unused staleness, archival, and retention. They never override quarantine, invalid evidence, version incompatibility, or contradiction quarantine (`src/learning/curator.rs:curate_one`). |

## Architecture review

- Responsibility boundaries: observation (`experience`), extraction (`extract`/`reflect`), validation (`recipes`), approval (`mod`), promotion (`skills`, `recipe_catalog`), retrieval (`retrieval`), migration (`migration`), consolidation (`curator`/`curator_scan`/`curator_state`), persistence (`store`/`retention`), and evaluation (`evaluation`).
- Size: all learning files are at or below 400 lines; `tests/architecture.rs` has no learning grandfather entries.
- Coupling: `learning` no longer depends on `context` for token estimation (shared `src/token.rs`). `recipe_catalog` still uses the context skill catalog as an explicit integration boundary; no new trait layer was introduced under the feature freeze.
- Duplication: shared age arithmetic moved to `learning/time.rs`; shared token estimation moved to `token.rs`.
- State transitions: approval, promotion, validation, rejection, curator, and migration use explicit lifecycle states. `rollback` is an intentional recovery operation that returns to `VALIDATED` for re-approval.
- No new engine, runtime, storage system, or dependency was introduced.

## Verification evidence

From `harness/tools/harness` unless noted:

| Command | Result |
| --- | --- |
| `cargo fmt --all -- --check` | PASS |
| `cargo clippy --workspace --all-targets --all-features -- -D warnings` | PASS |
| `cargo test --workspace --all-features` | PASS (30 test targets, exit 0) |
| `cargo test --workspace --no-default-features` | PASS |
| `cargo test --doc` | PASS |
| `cargo doc --workspace --all-features --no-deps` | PASS |
| `cargo package --workspace --allow-dirty` | PASS with verification build |
| Packaged crate built in a temp directory outside the repository with `--offline` | PASS |
| `cargo deny check` (from `tools/harness`) | PASS: advisories, bans, licenses, sources |
| `cargo audit` (from `harness/`) | PASS: 119 locked dependencies |
| `cargo machete` | PASS: no unused dependencies |
| `just source-guard` (ecosystem root) | PASS |
| `just security` (ecosystem root) | **PASS** after root-cause fix: `cargo metadata` now runs inside the checkout so Cargo discovers the ecosystem patches, and the stale `axvora/Cargo.lock` entry was regenerated. |
| `cargo udeps` | **NOT VERIFIED**: the pinned stable toolchain rejects `-Z binary-dep-depinfo`; `cargo machete` is the available substitute. |

## Local benchmark (debug build)

Synthetic, reproducible, no model calls; run with
`cargo test --test learning_bench -- --nocapture`. Apple Silicon, 100
experiences and 200 artifacts.

| Measurement | Result |
| --- | --- |
| Record 100 experiences | ~6.1 s typical (~61 ms each; 5.6-13.9 s observed under shared-machine load) |
| Batch insert 200 artifacts | 16-26 ms |
| 100 recalls over 200 artifacts | ~814 ms (MRR 1.000) |
| Curator over 200 artifacts | 166-183 ms |
| Pack export 200 artifacts | 53-61 ms |
| Pack validate | 36-37 ms |
| Pack import 200 artifacts | 66-70 ms |
| Context metadata for 5 hits | 115 tokens (115 tokens of full content in this short-content fixture: no savings here) |
| Lock contention: 12 sequential vs 12 concurrent records | ~0.73 s sequential; ~0.71-1.54 s concurrent (serialized, no lost updates) |
| Storage growth | 1.15 MB |
| RSS (test process) | ~5.5 MB -> ~11.4 MB |

These are debug-build engineering measurements, not productivity measurements.

## Evaluation readiness

The A/B/C protocol and run-report schema are in
`learning-evaluation.md`. Configurations are A (agent only), B (agent +
Harness), and C (agent + Harness + validated learned knowledge), with identical
repository revisions, model settings, requirements, and acceptance tests. Live
agent runs require an explicit budget and are **BLOCKED** here. Productivity
improvement remains **UNVERIFIED**.

## Remaining risks and blockers

1. Approval actor identity is not authenticated. Only an external identity
   contract could fix this; none exists in the Harness, and inventing one is out
   of scope.
2. Pack checksums provide integrity, not authorship. Imported knowledge must be
   reviewed, locally validated, and approved.
3. Evidence documents are local and unsigned; freshness and command matching
   are the available authenticity checks.
4. Two crash windows remain (skill file vs artifact update; pack artifacts vs
   ledger append). They cannot activate unapproved knowledge.
5. Real A/B/C productivity evaluation is blocked on agent runtime and budget.
6. Resolved: the ecosystem-wide `just security` gate now passes. The
   `axvora-ai` feature mismatch was a symptom of running `cargo metadata` from
   a temporary directory (no patch discovery) against a stale lockfile.
