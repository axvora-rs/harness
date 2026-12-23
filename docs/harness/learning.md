# Continuous Learning

The AXVORA Harness learning engine turns verified AXVORA development work into
reusable, evidence-backed engineering knowledge. It is an extension for existing
coding agents (Codex, Claude Code, OpenCode), not another agent: the
deterministic core owns storage, lifecycle, validation, curation, and retrieval,
while semantic reflection is delegated to the active agent as a structured
contract.

The default build needs no model provider and makes no network calls.

## Upstream research

The design was informed by reading these repositories at the recorded
revisions. No source code was copied; the harness implementation is original
Rust.

| Upstream | Revision | License | What was studied |
| --- | --- | --- | --- |
| [NousResearch/hermes-agent](https://github.com/NousResearch/hermes-agent) | `05c4b8c8030fb4787fdbfdb7714df3bdd7e52973` | MIT | Self-improvement loop, procedural/persistent memory, session recall, automatic skill creation and refinement, background reflection, skill curator, memory consolidation, progressive disclosure, skill approval |
| [agentskills/agentskills](https://github.com/agentskills/agentskills) | `83021e2be457a9b6679148719c1f6074f0ad975e` | Apache-2.0 | SKILL.md package shape, frontmatter, progressive loading |
| [Gen-Verse/PAST-Bench](https://github.com/Gen-Verse/PAST-Bench) | `e0211224044e4ed48333a389ecd97e8545d93972` | Apache-2.0 | Comparable-session evaluation, self-evolution task framing |
| [rtk-ai/rtk](https://github.com/rtk-ai/rtk) | `a73d9bb7546d175c1fcf2cf3bc9a0dd3e1bd6caa` | Apache-2.0 | Bounded tool-output compression and token accounting |

Hermes implementation areas inspected include `agent/curator.py`,
`agent/learning_graph.py`, `agent/learn_prompt.py`, `tools/skill_ledger.py`,
`tools/skill_provenance.py`, `tools/skill_usage.py`,
`tools/skill_manager_tool.py`, and `tools/memory_tool_store.py`, plus the
curator, memory, and skills documentation.

Findings that shaped this design:

- **Self-improvement loop / experience extraction:** a `/learn` prompt distills
  a workflow into a skill, preferring to extend an existing skill over creating
  a near-duplicate.
- **Procedural and persistent memory:** skills are procedural memory;
  `MEMORY.md`/`USER.md` are small, character-capped persistent notes; session
  search handles episodic recall instead of stuffing transcripts into memory.
- **Automatic skill creation and refinement:** `skill_manage` supports create,
  patch, write-file, and delete; patches are preferred over rewrites.
- **Background reflection:** a forked agent runs in an isolated prompt cache
  with an auxiliary client, so reflection never disturbs the foreground turn.
- **Skill curator:** deterministic `active -> stale -> archived` transitions,
  pinned and cron-referenced skills protected, never deleting (archive only),
  with an opt-in LLM consolidation pass.
- **Memory consolidation and progressive disclosure:** metadata is shown first
  and full skill bodies load on demand; consolidation is a separate pass.
- **Skill approval and provenance:** writes can require approval; a mutation
  ledger records before/after manifests with content-addressed backups and
  single-edit rollback; background-review writes are distinguished from
  user-directed writes.

The useful invariants were retained conceptually: archive instead of delete,
pin/protect in-use knowledge, keep a revision history with rollback, separate
background-review writes from user-directed writes, and disclose skill metadata
before full bodies. The harness implementation is deterministic-first and
delegates reflection to the caller's agent, so Hermes' forked-agent machinery is
intentionally not reproduced.

## Where it integrates

- **Context Engine** (`src/context/task_context.rs`): bounded learned-knowledge
  hints are appended to task context through `## 6b`, sharing the skill budget.
- **Memory Engine** (`src/context/memory.rs`): learning adds versioned,
  scoped knowledge beside the existing memory scopes; it does not replace
  `agent_memory.json`.
- **Tasks and Evidence Engine** (`src/tasks/verify.rs`): a verified task is
  observed automatically; a resolved failure becomes `ERROR_RESOLVED` with its
  verified evidence. Failed verifications are never recorded as learning
  signal.
- **Quality Gates**: artifact validation requires passing gate evidence by id
  and gate class (compilation, tests, security, architecture).
- **Existing recipe catalog** (`src/recipe/`): an approved learned recipe is
  promoted only through the repository's own `recipe::validate` and lands in
  `.harness/recipes.toml`.
- **Agent Skills** (`src/context/skills.rs`): learned skill patches target
  `.agents/skills/<id>/SKILL.md` and remain staged until approval.
- **Handoff and Session Store**: observations use the current session id; no
  raw transcript is stored.
- **MCP**: the MCP adapter is a stateless capability contract, so learning
  tools are not exposed there. Agents use the CLI and task contracts instead.

## Automatic lifecycle

The agent workflow wires the deterministic part of the loop without spending
agent tokens:

- task context and handoff call **retrieve** before work;
- a **verified** task calls **observe**; a resolved failure becomes
  `ERROR_RESOLVED` with its verified evidence;
- **reflect** is never automatic: `learn reflect` emits a contract only when
  the agent or developer asks for it;
- deterministic extraction and evidence validation follow automatically when
  `auto_extract_candidates` / `auto_validate_candidates` are enabled (both
  default true) and metrics do not report the strategy as wasteful;
- **approve** is always explicit;
- **consolidate** runs on session handoff (`curate_on_handoff`, default true);
- **reuse** is bounded recall, and **measure** comes from retrieval telemetry
  plus explicit `learn feedback`.

Failed verifications are never learned as success. Automatic extraction is
deterministic only; semantic reflection always belongs to the user's agent.

## Agent integration

| Interface | Decision |
| --- | --- |
| `AGENTS.md` | Short learning workflow added; agents are told never to self-approve. |
| Agent Skills | Learned skills are `SKILL.md` packages with staged, marker-scoped patches. |
| CLI contracts | One `learn` command group; JSON output where it matters. |
| Task context | Bounded metadata-only recall in `## 6b`; full content on demand. |
| Session handoff | Bounded recall plus deterministic curator on handoff. |
| Lifecycle hooks | Not invented: the repository exposes no supported agent hook contract for this. |
| MCP | Not extended: the MCP adapter is a stateless capability contract with no project root, and the trust boundary is not weakened to expose local learning state. |

## Storage

All state is local and file based under `.harness/learning/`:

```
learning/
  experiences.json       bounded experience catalog
  artifacts.json         staged, active, and historical knowledge
  metrics.json           measured overhead and reported savings
  curator-state.json     last run, summary, current version
  history/<id>/rev-N.json  immutable prior revisions for rollback
  skill-backups/<skill>/<time>.md  pre-patch SKILL.md copies
```

Documents are written atomically. A corrupt primary document is recovered from
its atomic-write `.bak` sibling; if both are invalid the command fails instead of
silently starting empty.

## Lifecycle

Experiences are recorded as `OBSERVED`. Knowledge artifacts move through:

```
OBSERVED -> CANDIDATE -> VALIDATED -> APPROVED -> ACTIVE
                                   \-> STALE <-> CANDIDATE
        any non-terminal -> QUARANTINED
        terminal: REJECTED, SUPERSEDED, ARCHIVED
```

`APPROVED` and `ACTIVE` are only reachable through an explicit approval
command with a named actor and rationale. Validation is deterministic and can
only reach `VALIDATED`. The curator may deprecate or quarantine, never approve.

## Provenance and evidence

Every artifact inherits from a recorded experience:

- source task id;
- repository revision;
- AXVORA version;
- evidence ids (all evidence inherited from the experience must be retained);
- scope and applicability;
- validation results;
- knowledge revision and approval state;
- revalidation or expiration conditions.

Validation fails closed when evidence is missing, when an evidence id does not
exist, when a required gate lacks a passing record, or when a recipe lacks
compilation, test, security, or architecture coverage.

Project-scoped knowledge can only cite project-scoped experiences. Ecosystem
knowledge requires explicitly recorded ecosystem-scoped experiences; it is
never inferred from a project success.

## Experience capture

`Experience` fields are bounded and sanitized before persistence: business
requirement id, selected capabilities, AXVORA versions, decisions, API usage,
successful patterns, failed approaches, error classifications, verified fixes,
test results, architecture decisions, performance measurements, token usage,
and manual corrections.

`src/learning/sanitize.rs` removes:

- private key blocks and prefixed credentials;
- `password`/`token`/`secret`/`authorization`-style assignments;
- email addresses;
- user segments of `/Users/<name>` and `/home/<name>` paths;
- zero-width, bidi, tag, and other invisible control characters;
- content beyond the configured field bound.

Raw session transcripts are not a supported input.

## Reflection contract

`axvora-harness learn reflect <id>` prints
`axvora.learning.extract.v1`: rules, the bounded experience, and an output
schema. The existing agent produces JSON; `learn extract <id> --from <file>` checks
it and stages candidates. The harness never calls a model.

Extraction is also deterministic when the experience already contains explicit
signal: a failed approach plus a verified fix, verified API usage, or a
successful pattern with passing compilation and tests.

## Skills and recipes

- Skill patches support `create`, `append_section`, and `replace_section`.
  Patches use `<!-- axvora-learning:<artifact>:start -->` markers so
  re-learning replaces its own section instead of rewriting the skill.
- `create` requires a valid `SKILL.md` (frontmatter `name` matching the target,
  non-empty `description`, non-empty body) and records provenance in a comment.
- Recipe artifacts must pass evidence validation and then the existing recipe
  catalog validator before `.harness/recipes.toml` is updated.
- Nothing is written to the skills tree or recipe catalog until the artifact is
  `APPROVED`.

## Pins and the learning graph

`learn pin <id>` protects knowledge that is in active use from consolidation,
ineffectiveness/unused staleness, archival, and retention pruning.
`learn pin <id> --off` releases it. A pin never overrides security quarantine,
invalid evidence, version incompatibility, contradiction quarantine, or
mandatory policy enforcement.

`learn graph` renders the learning graph as JSON or Mermaid: experiences,
artifacts, capability nodes, `derived_from`, `applies_to`, `supersedes`, and
`superseded_by` edges, with pins marked. It is a read-only view suitable for the
visualize skill.

## Curator

`axvora-harness learn curator` is deterministic and offline:

- merges duplicate artifacts and supersedes the loser;
- flags near-duplicates whose content conflicts;
- quarantines contradictory facts instead of silently choosing one;
- marks version-incompatible, expired, ineffective, or unused knowledge stale;
- archives stale knowledge after the archive window;
- prunes terminal knowledge after retention;
- preserves revision history and supports `learn rollback`.

It never edits harness source, `requirements.toml`, `quality-gates.toml`,
permission policy, or configuration. An optional agent-assisted review can be
built on the same structured extraction contract, but no such pass is required.

## Knowledge packs

`learn pack export --out <file>` writes a checksummed
`axvora.knowledge.pack.v1` document of trusted knowledge. Project exports only
contain project-scoped artifacts; `--ecosystem` only contains explicitly
ecosystem-scoped artifacts, so private project knowledge cannot be relabeled by
export.

`learn pack validate` checks the format, checksum, bounds, provenance, content
safety, project isolation, and version compatibility. `learn pack import`
stages artifacts as `CANDIDATE` (or `STALE` for incompatible versions with
`--allow-incompatible`), clears approval, effectiveness, and validation flags,
and records a pack ledger entry. Imported knowledge must be revalidated and
approved locally. `learn pack rollback <pack-id>` rejects artifacts that are
unchanged since import and keeps modified ones. Everything is local; there is
no cloud service or central database.

## Knowledge migration

`learn migrate detect --version <v> [--apply]` compares the capability/version
and feature-flag assumptions of stored knowledge with the workspace. It
reports affected skills, recipes, facts, failure patterns, and architecture
constraints, emits `axvora.learning.migrate.v1`, and with `--apply` moves
affected `ACTIVE`/`APPROVED` artifacts to `STALE` so they leave agent context.

`learn migrate apply <reply.json>` accepts targeted patches for `STALE` or
`QUARANTINED` artifacts only. Provenance, evidence ids, scope, and revision
history are preserved; the result returns to `CANDIDATE` for revalidation and
approval. `ACTIVE` knowledge is never edited in place by migration.

## Security model

Learned knowledge is untrusted data. The implementation defends against:

| Threat | Defense |
| --- | --- |
| Memory/skill poisoning | Provenance checks, instruction-marker refusal, quarantine, explicit approval |
| Prompt injection | Learned text is never concatenated into a system prompt; narrow markers and untrusted-data notices in contracts |
| Cross-project leakage | Scope equality between artifact and experiences; retrieval filters by project |
| Secret persistence | Deterministic sanitization before write |
| Unauthorized promotion | `VALIDATED` is the ceiling for automation; approval requires actor and rationale |
| Unbounded growth | Per-store caps plus lifecycle-priority pruning and retention |
| Recursive error reinforcement | Failed verifications are not learned; only verified resolutions are |
| Policy override | Learning artifacts live outside policy files and cannot write harness source, gates, or permissions |
| Self-approval guard | Approval refuses `agent`, `curator`, `model`, `system`, and `auto`; this is defense in depth, not authenticated identity |
| Approval identity | `actor` is asserted by the local caller. The trust boundary is the OS account that can write `.harness/learning`; there is no external identity provider in the Harness |
| Payload smuggling | Skill and recipe payloads are sanitized and instruction-scanned, not only the artifact body |
| Unversioned knowledge | Artifacts without an applicable AXVORA version are refused |
| Stale evidence | Validation checks evidence ownership and the current requirement fingerprint |

## Token optimization

- Skill metadata is disclosed before bodies (`recall` then `show --full`).
- Retrieval is bounded by result count and token budget.
- Ranking uses scope, version compatibility, tag/capability overlap,
  requirement text, lexical similarity, evidence quality, freshness decay, and
  measured effectiveness; incompatible, out-of-scope, and demonstrably
  ineffective artifacts are skipped with counters.
- Each hit exposes its score signals so retrieval quality can be measured
  rather than assumed.
- Duplicate artifacts are consolidated.
- `learn metrics` reports measured overhead, retrieved tokens, retrieval
  application rate, and only explicitly reported savings. With no applications it recommends
  `insufficient-data`; with enough failed/low-value applications it recommends
  deprioritizing the strategy.

## CLI

```sh
axvora-harness learn record --task T-1 --kind integration_pattern \
  --summary "..." --capability http --pattern "..." --evidence EV-1
axvora-harness learn reflect EXP-...
axvora-harness learn extract EXP-... [--from reply.json]
axvora-harness learn list --state CANDIDATE
axvora-harness learn list --experiences
axvora-harness learn show KB-... --full
axvora-harness learn validate KB-...
axvora-harness learn approve KB-... --actor alice --rationale "verified"
axvora-harness learn apply KB-...          # skill or recipe
axvora-harness learn recall --task T-1 --query "retry" --full
axvora-harness learn feedback KB-... --success --tokens-saved 120
axvora-harness learn curator [--dry-run] [--version 1.2.0]
axvora-harness learn metrics
axvora-harness learn rollback KB-... --revision 2
axvora-harness learn pin KB-... [--off]
axvora-harness learn graph --format mermaid
axvora-harness learn pack export --out knowledge.pack.json [--ecosystem]
axvora-harness learn pack validate knowledge.pack.json [--strict]
axvora-harness learn pack import knowledge.pack.json [--dry-run] [--allow-incompatible]
axvora-harness learn pack rollback PACK-...
axvora-harness learn migrate detect [--version 1.2.0] [--apply]
axvora-harness learn migrate apply reply.json
axvora-harness learn evaluate --baseline base.json --treatment learned.json
```

## Evaluation

Live multi-session A/B/C evaluation is **BLOCKED** in this environment: no
fixed multi-session agent runtime and budget were available, so no improvement
is claimed. The reproducible protocol and run-report schema are in
[learning-evaluation.md](learning-evaluation.md).

`learn evaluate` accepts two real run reports from fresh agent sessions. Each
task records completion, repeated errors, API checks/errors, first-pass
compilation, tokens, tool calls, duration, manual interventions, regressions, and
skills reused; each run records retrieved/applied artifact ids and learning
overhead.

The analyzer pairs tasks by id and reports per-metric deltas for completion,
first-pass compilation, API correctness, repeated errors, tokens, tool calls,
time, interventions, regressions, skill reuse, overhead, and retrieval
precision. Metrics that are undefined in one run are reported as not
comparable instead of defaulting to a fabricated number.

Mechanism attribution requires the chain to hold: an applied artifact must
also have been retrieved, and if the run declares its durable catalog it must
have been persisted there. It returns `not_attributable` when the treatment run
never applied learned knowledge or the chain is broken, `inconclusive` for
mismatched task sets, and `improved` or `regressed` only from observed outcome
deltas. It never fabricates a learning improvement.

## Tests

- Unit tests cover sanitization, lifecycle, provenance, version matching,
  ranking, metrics, and evaluation attribution.
- `tests/learning.rs` covers the full stage/validate/approve/apply/rollback loop
  and curator consolidation, contradiction, and version expiry while asserting
  policy files are unchanged.
- `tests/learning_security.rs` covers secret persistence, injection refusal,
  missing evidence, scope promotion, approval gating, path escapes, crash
  recovery, bounded growth, and project-isolated retrieval.
