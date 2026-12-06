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
