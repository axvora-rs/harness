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
| [openai/codex](https://github.com/openai/codex) | `2f7707b` | Apache-2.0 | Deferred tool exposure, BM25 tool search, namespaced tool identity, incremental activation | Concept reuse for the routing layer; no code or dependency |
| [modelcontextprotocol/rust-sdk](https://github.com/modelcontextprotocol/rust-sdk) | `09329ad` | MIT to Apache-2.0 transition | Client-side `tools/list` pagination, `list_changed` invalidation, capability negotiation | Protocol semantics reused in `routing/mcp.rs`; no dependency |
| [modelcontextprotocol/modelcontextprotocol](https://github.com/modelcontextprotocol/modelcontextprotocol) | `fb2bcf7` | MIT to Apache-2.0 transition | Tool list pagination, annotations, untrusted-server guidance | Specification followed; no code |
| [NousResearch/hermes-agent](https://github.com/NousResearch/hermes-agent) | `7c125065` | MIT | Skill precedence across consumers, progressive disclosure, conditional activation, trust scanning, curation | Concepts reused; no code or dependency |
| [anthropics/skills](https://github.com/anthropics/skills) | `719bc4d` | No root LICENSE file | SKILL.md packaging and progressive references | Reference only; not adopted |
| [rafae-gill/mcp-tool-rag](https://github.com/rafae-gill/mcp-tool-rag) | `d3abcf4` | MIT | Permission-before-ranking tool retrieval, hybrid RRF, namespaced catalog | Retrieval design reused; no dependency (`numpy`/embeddings not needed) |
| [arunmm8335/semantic-tool-router](https://github.com/arunmm8335/semantic-tool-router) | `b0fbce6` | MIT | Metadata-aware tool filtering, read-query safety demotion, hybrid lexical/semantic scoring | Concepts reused; no dependency |
| [buanzo/metamcp-tools](https://github.com/buanzo/metamcp-tools) | `c801a0a` | Apache-2.0 | Server allow/deny configuration, tool cache, secret redaction in child config | Configuration and redaction patterns compared; no code |
| [amrittmishra/mcp-semantic-tool-routing-benchmark](https://github.com/amrittmishra/mcp-semantic-tool-routing-benchmark) | `707c041` | MIT (code), separate data license | 101 operations, 18 synthetic servers, 505 labelled queries | Evaluation design reference; dataset not vendored |

New candidates were cloned into an isolated research directory outside this
repository at the commits above; only licenses, structure, source, and tests
were read. Nothing was copied and no dependency was added.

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
- **codex** exposes deferred tools through a `tool_search` tool whose BM25
  index is built lazily from deferred tool metadata, applies exposure policy
  while selecting ranked entries, and caches the handler keyed on source
  identity (`2f7707b`, `codex-rs/core/src/tools/handlers/tool_search.rs`).
- **hermes-agent** keeps one `(tier, dir)` precedence ordering shared by the
  prompt index, slash commands, `skill_view`, preload, and cron; refuses to let
  a same-named skill shadow another unless the files are provably the same
  skill; walks skill roots with symlink-cycle pruning; and gates skill content
  behind trust scanning keyed by a content hash (`7c125065`,
  `agent/skill_utils.py`, `tools/skills_guard.py`, `agent/curator.py`).
- **mcp-tool-rag** filters tools by permission *before* ranking so forbidden
  names never leak, fails closed when no permission predicate is supplied, and
  fuses lexical and embedding rankings with reciprocal-rank fusion at
  `k = 60` (`d3abcf4`, `mcp_tool_rag/router.py`, `retrievers.py`).
- **semantic-tool-router** applies rigid metadata/permission filters and a
  read-query safety penalty that demotes destructive tools, with hybrid
  scoring weighted 40% BM25 by default (`b0fbce6`).
- **metamcp-tools** validates gateway configuration with allow/deny server
  lists, persists a bounded tool cache, and redacts secret-looking keys before
  writing child configuration (`c801a0a`, `src/metamcp_tools/`).
- **rust-sdk / mcp-spec** define `tools/list` as paginated with `nextCursor`
  and `notifications/tools/list_changed` invalidation, and state that clients
  must treat tool annotations as untrusted unless the server is trusted
  (`09329ad`, `fb2bcf7`).
- **mcp-semantic-routing-bench** publishes 505 English queries over 101
  operations on 18 synthetic MCP servers with gold labels, and documents its
  own limits: synthetic, English-only, balanced by construction
  (`707c041`, `dataset/DATASET_CARD.md`).

## Not adopted in this change

- **ast-grep/ast-grep** (structural search/rewrite) and **dagger/dagger**
  (container pipelines) were not needed for the deterministic spec,
  capability, recipe, and topology engines implemented here. They remain
  candidates for structural validation and deployment preparation.
- **rtk-ai/rtk** is already integrated through the context engine's RTK
  output optimization; no second integration was added.
