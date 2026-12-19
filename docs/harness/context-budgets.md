# Context Profiles & Token Budget Management

Context window bloat slows agent reasoning, increases cost, and dilutes model attention. AXVORA enforces configurable context profiles with category-level token budgets.

## 1. Context Profiles

Configured in `.harness/context/config.toml`:

| Profile | Total Retrieval Tokens | Source Budget | Docs Budget | Skills Budget | RepoMap LOD | Use Case |
|---|---|---|---|---|---|---|
| **`minimal`** | 2,000 | 1,200 | 500 | 300 | 1 | Quick bug fixes, typo corrections, single-file edits |
| **`balanced`** | 8,000 | 4,500 | 2,000 | 1,000 | 2 | Standard task implementation (Default) |
| **`deep`** | 16,000 | 10,000 | 3,500 | 1,500 | 3 | Multi-crate architectural features, complex refactoring |
| **`security_review`** | 12,000 | 7,000 | 3,000 | 1,200 | 2 | Security audits, crypto boundary reviews, ASVS checks |
| **`architecture_review`** | 12,000 | 6,000 | 4,500 | 1,000 | 2 | Modular monolith boundaries, service extraction |
| **`recovery`** | 4,000 | 2,000 | 1,000 | 500 | 1 | Resuming interrupted sessions, blocker investigation |

## 2. Inviolable Content Invariants

Token budgets trim context progressively, but **MUST NEVER** truncate or discard:
1. Mandatory security standards and trust boundaries.
2. The active requirement's acceptance criteria.
3. Quality gates required for task verification.
4. Active blockers and their remediation constraints.

## 3. Token Estimation Model

AXVORA uses a conservative, deterministic estimation model without external network tokenizer calls:
- Character heuristic: $\text{chars} / 3.8$
- Word heuristic: $\text{words} \times 1.3$
- Estimate: $\max(\text{char\_estimate}, \text{word\_estimate}, 1)$

This safely over-estimates token usage by 5–10%, ensuring context bundles never overflow model window limits.
