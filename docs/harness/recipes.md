# Application recipes

`.harness/recipes.toml` declares reusable, version-aware slices of an AXVORA
application. Recipes are project-owned so they always target the project's
real capability catalog, gates, and skills.

```toml
[[recipes]]
id = "rest-crud"
title = "REST CRUD resource"
summary = "Tenant-scoped CRUD over one aggregate."
since = "0.1.0"
# until = "1.0.0"
capabilities = ["tenancy", "persistence"]
skills = ["axvora-api"]
gates = ["fmt", "test"]
architecture = ["domain/application/infrastructure separation"]
security = ["authorize before mutation", "scope every query by tenant"]
config = ["AXVORA_TENANT_MODE"]
template_dir = "recipes/rest-crud"
acceptance = ["cargo test -p contract-hub"]
```

## Validation

`recipe check` verifies that:

- recipe ids are unique and the version window is valid;
- every required capability exists and is available at `--version`;
- every gate exists in `.harness/quality-gates.toml`;
- referenced skills exist in the skill catalog (warning);
- the template directory exists and acceptance commands are non-empty;
- architecture and security constraints are declared;
- configuration keys are `UPPER_SNAKE_CASE`, and secret-looking keys are
  flagged because secrets must be supplied at runtime, never stored.

Use `--strict` to treat warnings as failures.

## Rendering

```sh
axvora-harness recipe render rest-crud --version 0.2.2 --into apps/contracts --dry-run
axvora-harness recipe render rest-crud --version 0.2.2 --into apps/contracts
axvora-harness recipe render rest-crud --version 0.2.2 --into apps/contracts --force
```

Rendering is two-phase and fail-closed:

1. Every template file is read and substituted before anything is written.
2. Every destination is preflighted; existing files abort the render unless
   `--force` is given.
3. Template symlinks are rejected. The target must be outside the template.

Available variables:

| Variable | Value |
| --- | --- |
| `{{ recipe.id }}` / `{{ recipe.title }}` | Recipe identity |
| `{{ capability.<id>.title }}` | Capability title |
| `{{ capability.<id>.since }}` | First providing version |
| `{{ capability.<id>.version }}` | Selected AXVORA dependency version (set with `--version`) |
| `{{ capability.<id>.crate }}` | First implementing crate |
| `{{ capability.<id>.module }}` | First crate as a Rust module path (`-` → `_`) |
| `{{ capability.<id>.contracts }}` | Comma-separated contracts |
| `--set key=value` | Explicit project value |

Unknown variables are errors; no partial output is written.

## Commands

```sh
axvora-harness recipe list [--version 0.2.0]
axvora-harness recipe show rest-crud
axvora-harness recipe check [--version 0.2.0] [--strict]
axvora-harness --json recipe check
```
