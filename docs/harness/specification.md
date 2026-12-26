# Capability discovery and business specifications

The specification engine turns a business idea into reviewed AXVORA
requirements without an LLM in the loop. It is paired with a version-aware
capability catalog so an agent selects capabilities that exist at the AXVORA
version a project targets.

Both inputs live in the consuming project:

```text
.harness/capabilities.toml   capability catalog (owned by the project)
.harness/requirements.toml   approved requirements (written by `spec apply`)
spec.md                      business specification (owned by the project)
```

## Capability catalog

```toml
[[capabilities]]
id = "tenancy"
title = "Multi-tenancy"
summary = "Tenant-scoped storage and authorization."
status = "stable"          # stable | preview | experimental | deprecated | planned
since = "0.1.0"            # first AXVORA version providing it
until = "1.0.0"            # optional: first version that removed it
tags = ["tenancy", "security"]
crates = ["axvora-tenancy"]
docs = ["docs/tenancy.md"]
contracts = ["TenantScope"]
gates = ["fmt", "test"]
requirements = ["TENANCY-001"]
```

Resolution rules:

- A capability is available when `since <= version` and, if `until` is set,
  `version < until`.
- `status = "planned"` is never resolved, regardless of version.
- A tag matches a capability by exact tag (case-insensitive) or by capability
  id.
- Invalid catalogs fail closed: duplicate ids, unparsable versions, or an
  `until` that is not greater than `since` are errors.

Commands:

```sh
axvora-harness capability list
axvora-harness capability list --version 0.2.0 --tag tenancy
axvora-harness capability show tenancy
axvora-harness capability resolve --version 0.2.0 --tag tenancy --require tenancy
```

`resolve` exits with a blocked error (exit code 3) when a `--require` tag has
no capability at that version.

## Verifying the catalog against real source

```sh
axvora-harness capability verify
axvora-harness capability verify --version 0.2.0 --strict
```

Verification cross-checks every claim against `cargo metadata` and source:

- every declared crate is a workspace package or a direct path dependency's
  workspace package;
- package versions are inside the `since`/`until` window;
- every required Cargo feature is actually exported by the crate;
- every `contracts` and `symbols` entry appears in the implementing crate's
  library source;
- local `docs` and `examples` paths exist;
- referenced requirement ids are registered;
- capabilities are available at the target version (warning otherwise);
- deprecated and planned lifecycle claims are consistent.

Capability records can declare `public_imports` as a map from Cargo package
name to Rust paths relative to that crate root, and `config` as required
application configuration key names in `UPPER_SNAKE_CASE` (values are never
stored in the catalog). When present, Harness creates
an isolated consumer crate and runs an offline `cargo check` with the declared
features and the transitive capability dependency closure. This catches
private or missing API paths, unavailable features, and Cargo dependency
conflicts. Rust files listed under `examples` are compiled in the same kind of
consumer project; examples are not executed. Other example paths are only
checked for existence until an explicit sandbox execution policy is available.

`capability verify --json` includes per-capability evidence: source revision,
working-tree state, local crate versions and paths, requested features, methods, status, supporting
facts, diagnostics and known limitations. A local patched checkout is recorded
as `local_path`; this does not establish that the matching registry artifact
has been published. Consumer builds reuse Cargo's target cache under the
project's `target/harness-capability-consumers` directory.

Cargo metadata is the source of truth; the catalog never duplicates package
versions or feature lists by hand. `--strict` turns warnings into failures.
Published registry versions are not queried (the harness stays offline and
network-free); the local manifest version is checked instead.


## Business specification format

The parser accepts a strict Markdown subset. Unsupported sections or fields
are errors with a line number, never silently dropped.

```markdown
# Business specification: Invoice management

## Goal

Tenants can issue invoices.

## Capabilities

- tenancy
- persistence

## Requirement INV-001: Issue an invoice

Priority: P1
Tags: api, tenancy
Capabilities: tenancy
Depends on: INV-000
Gates: fmt, test
Required level: unit
Implementation: data/src/invoice.rs, runtime/src/api/invoice.rs

### Description

Create an invoice for the active tenant.

### Acceptance

- Invoice totals are computed server-side.
- Cross-tenant access is denied.
```

Supported structure:

| Element | Meaning |
| --- | --- |
| `# <title>` | Document title; `Business specification:` prefix optional |
| `## Goal` | Business outcome |
| `## Capabilities` | Capability ids requested by the specification |
| `## Requirement <ID>: <title>` | Start of one requirement |
| `Priority` | `P0`–`P3`, default `P1` |
| `Tags` | Comma-separated routing tags |
| `Capabilities` | Capability ids used by this requirement |
| `Depends on` | Requirement ids (`dependencies` and `depends` accepted) |
| `Gates` | Quality gate ids |
| `Required level` | `compile`, `unit`, `integration`, `real_provider`, `production` |
| `Implementation` | Comma-separated implementation paths |
| `### Description` | Free text |
| `### Acceptance` | `- ` bullets, one criterion each |

HTML comments are ignored, so specifications can carry review notes.

## Validation

`spec check` reports errors and warnings:

- Errors: missing title or requirements, missing acceptance criteria, unknown
  dependencies, dependency cycles, duplicate requirement ids, unknown
  capabilities (when a catalog exists), and unknown quality gates.
- Warnings: missing goal, implementation paths, gates, tags, or duplicate
  acceptance criteria; capability references that cannot be checked because no
  catalog exists.

Exit codes follow the harness contract: `2` for invalid input/configuration,
`3` for blocked capability requirements, `4` for refused registry rewrites.

## Planning

```sh
axvora-harness spec plan spec.md --version 0.2.0
axvora-harness --json spec plan spec.md --version 0.2.0
```

Planning is deterministic:

1. Requirements are grouped into dependency-ordered stages. Within a stage,
   requirements are ordered by priority and then document order.
2. Each requirement is mapped to its task id (`T-<requirement id>`), gates,
   routed skills (from the skill catalog), and capabilities. Explicit
   capabilities are kept; catalog capabilities are inferred from matching tags
   and filtered by the requested version.
3. A token estimate is reported per requirement and in total.

A dependency cycle is an error.

## Agent task bundles

```sh
axvora-harness spec tasks spec.md --version 0.2.0 --out .harness/context/tasks
axvora-harness --json spec tasks spec.md --version 0.2.0
```

Each requirement becomes one minimal bundle containing:

- the business objective and acceptance criteria;
- the AXVORA capabilities in scope at the target version, with crates,
  contracts and docs;
- the exact declared API surface (contract and symbol names, never invented
  signatures);
- routed skills and matching recipes;
- relevant source files (implementation paths plus implementing crates);
- architecture and security constraints from matched recipes;
- executable verification commands taken from the declared gates;
- a token estimate so context cost is observable.

Bundles are written as `<requirement id>.md` when `--out` is given, or printed
to stdout.

## Applying

```sh
axvora-harness spec apply spec.md --dry-run
axvora-harness spec apply spec.md
axvora-harness spec apply spec.md --force
```

Merging is append-only by default:

- A new requirement id is added.
- An identical requirement is reported unchanged.
- A changed requirement with the same id is a conflict and the registry is
  left untouched (exit code 4). `--force` replaces it explicitly.

This prevents a regenerated specification from silently weakening an approved
requirement. After applying, run `axvora-harness sync` to create tasks.
