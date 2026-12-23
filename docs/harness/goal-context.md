# Goal continuation context

Goal continuation prompts are assembled from authoritative harness state and
then executed through an existing runtime. They do not dump the repository or
the session history.

## Flow

1. Recover the goal (`goal show`) and its revision.
2. Review the previous session: verified facts, advisory assertions, unresolved
   items, requirement progress, evidence-backed task states.
3. Select the next ready task (`continuation::ready_task`) and the approved
   skills routed by its requirement tags.
4. Assemble the bounded task context package (`context task <id>`), which
   already gathers workspace contracts, graph neighbors, documentation,
   skills, learned knowledge, collaboration messages, and a token budget.
5. Attach only the package outline and an artifact reference to the prompt
   (`goal/context_brief.rs`), with the package's token estimate.
6. Validate the prompt against the live goal revision, context fingerprint,
   session, task ownership, scope, budget, skill inventory, required sections,
   size, and forbidden instructions.
7. Execute through an authorized runtime; completion is decided by
   `goal verify`, and verified work feeds the Learning Engine.

## What the prompt receives

- `## Task context`: package id, profile, estimated and maximum tokens, up to
  eight level-one headings, and the command that renders the full package.
- Selected skills (already routed by the Skill Engine) and the instruction to
  use only APPROVED knowledge through `learn recall`.

## What it deliberately excludes

- The full context package text (referenced by id instead).
- Session history, previous prompt text, and repository dumps.
- Raw collaboration messages beyond what the package already bounds.
- Any semantic/embedding call: goal composition is fully deterministic.

## Measured (2026-12-23, `T-AXV-HARNESS`, minimal profile)

| Artifact | Size |
|---|---|
| Full context package | 2869 chars, ~755 tokens |
| Prompt brief (outline + references) | 468 chars, ~117 tokens |
| Reduction | 83.7% of characters |

The package remains on disk and is reproducible with `context task <id>`, so
the prompt can stay small without losing access to the detail.

## Limitations

- The brief shows structure, not excerpts; an agent must run the reference
  command when it needs the detail.
- Live A/B/C dogfooding (conventional discovery vs deterministic retrieval vs
  adaptive retrieval with learned knowledge) has not been executed; it needs
  authorized, bounded live agent sessions with comparable tasks and models.
- Weight tuning for the optional embedding blend still has disjoint tuning and
  evaluation splits that disagree; no universally optimal weight is claimed.
