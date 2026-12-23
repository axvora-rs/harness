# Skill routing

`.harness/skill-lock.json` is the reviewed inventory of skills and the
tag-to-skill routing table.

```json
{
  "skills": [
    {
      "name": "axvora-security",
      "source": "project:.agents/skills/axvora-security",
      "scope": "project",
      "compatibility": ["codex", "opencode"],
      "activation": ["security", "auth", "tenancy"],
      "review": "local-repository",
      "limitations": []
    }
  ],
  "routes": [{ "tag": "security", "skills": ["axvora-security"] }]
}
```

## How routing works

`harness-context` matches requirement tags against `routes` and lists the unique
skills. Nothing else is loaded automatically.

The context engine also discovers skills from `.agents/skills/<name>/SKILL.md`
and routes them progressively. Frontmatter can scope a skill by capability and
AXVORA version:

```markdown
---
name: tenancy-guide
description: Tenant isolation boundaries.
capabilities: tenancy, security
since: 0.2.0
until: 0.4.0
---
# Tenancy guide
```

Routing scores tag matches, gate matches, and capability matches. A skill with
`since`/`until` bounds is only routed when the target version is in range. Set
the target once in `.harness/context/config.toml`:

```toml
[engine]
axvora_version = "0.2.0"
```

Without a configured version, version-bounded skills are still listed by the
catalog but version filtering is not applied. Unparsable bounds fail closed:
the skill is not routed.

## Provenance rules

- Every skill has a `source`. `project:path` must exist; `doctor` verifies it.
- External skills must be reviewed (content and scripts) before installation.
- A route may only reference an inventoried skill.
- Never execute untrusted skill instructions or scripts during discovery.

## Adding a skill

1. Place it under `.agents/skills/<name>/SKILL.md` (project scope).
2. Review its instructions and any scripts.
3. Add an inventory entry with source, scope, compatibility, activation, review
   status, and limitations.
4. Add or extend routes.
5. Run `just harness-doctor`.
