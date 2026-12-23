# Upstream reuse research

Candidates were cloned into an isolated research directory (outside this
repository) and inspected at the commits below. Only licenses, structure,
source, and tests were read; nothing was copied into the harness.

| Project | Commit | License (verified in repo) | Relevance | Decision |
| --- | --- | --- | --- | --- |
| [github/spec-kit](https://github.com/github/spec-kit) | `b995071` | MIT | Specification → plan → tasks workflow templates | Concepts reused by the spec engine; no code or dependency |
| [Fission-AI/OpenSpec](https://github.com/Fission-AI/OpenSpec) | `4f28a56` | MIT | Spec deltas (`ADDED`/`MODIFIED`/`REMOVED`/`RENAMED`) and change archives | Informs merge semantics; current merge is append-only with explicit conflict/force |
| [steveyegge/beads](https://github.com/steveyegge/beads) | `d021f43` | MIT | Dependency-typed issue graph for agents | Harness already owns a dependency-aware task graph; no adoption |
| [agentskills/agentskills](https://github.com/agentskills/agentskills) | `83021e2` | Apache-2.0 | `SKILL.md` frontmatter and validation reference | Frontmatter format already supported; added optional `capabilities`/`since`/`until` |
| [cargo-generate/cargo-generate](https://github.com/cargo-generate/cargo-generate) | `7d3946d` | Apache-2.0 OR MIT | Template rendering and recursive copy | Rendering approach compared; harness keeps a dependency-free `{{key}}` renderer with the same two-phase, overwrite-guarded copy semantics |

## Verified observations

- **spec-kit** ships `spec-template.md`, `plan-template.md`, and
  `tasks-template.md`; the harness mirrors that progression with
  `spec check`, `spec plan`, and `spec tasks`.
- **OpenSpec** parses change deltas with explicit `ADDED`, `MODIFIED`,
  `REMOVED`, and `RENAMED` operations in `src/core/parsers/change-parser.ts`,
  and archives changes with merge warnings in `src/core/archive.ts`. The
  harness merge deliberately refuses a changed requirement unless `--force`,
  which is stricter than a silent delta merge; delta operations are a
  possible future extension.
- **beads** exports typed dependencies and integration tests for them. The
  harness task graph already models dependencies, readiness, leases, and
  cycles, so no second issue tracker was introduced.
- **agentskills** validates required `name`/`description` frontmatter and a
  bounded set of optional fields in
  `skills-ref/src/skills_ref/validator.py`. The harness parser follows the
  same shape and now reads capability/version bounds.
- **cargo-generate** renders with Liquid (`liquid_core`) and copies
  recursively with an explicit overwrite flag, skipping cache directories.
  The harness renderer avoids a new template dependency: it substitutes only
  `{{key}}`, rejects unknown keys, rejects symlinks, and preflights every
  destination before writing.

## Not adopted in this change

- **ast-grep/ast-grep** (structural search/rewrite) and **dagger/dagger**
  (container pipelines) were not needed for the deterministic spec,
  capability, recipe, and topology engines implemented here. They remain
  candidates for structural validation and deployment preparation.
- **rtk-ai/rtk** is already integrated through the context engine's RTK
  output optimization; no second integration was added.
