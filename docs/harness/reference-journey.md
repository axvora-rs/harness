# Reference application journey

`reference/contract-hub/` is a standalone AXVORA application, deliberately
outside the Harness Cargo workspace. It verifies the developer journey end to
end against real AXVORA contracts.

## Contents

- Customer and contract management with domain invariants.
- `axvora-tenancy`: tenant-owned records plus `ensure_tenant` guards.
- `axvora-authz`: deny-by-default RBAC for every use case.
- `axvora-observability`: readiness and Prometheus metrics.
- `axvora-core`: validated service identity.
- Ports and adapters for persistence, events, authorization, notifications,
  and health; in-memory providers keep it runnable without infrastructure.
- Domain events and best-effort notifications.
- Harness artifacts: `spec.md`, `.harness/capabilities.toml`,
  `.harness/recipes.toml` with a renderable template, and three topology
  documents (modular monolith, independent services, hybrid).

`journey.sh` runs:

```text
Idea (spec.md)
  → specification validation        spec check
  → implementation plan             spec plan
  → agent task bundles              spec tasks
  → registry apply + tasks          spec apply, sync
  → capability discovery            capability verify --strict
  → skills and recipes              recipe check --strict
  → recipe render + acceptance      cargo test on the generated crate
  → deployment topology             topology check (3 shapes)
  → quality gates                   check --tier fast, standard
```

## Observed measurements

Environment: macOS (darwin), Rust 1.94, warm Cargo build cache. Seconds have
one-second resolution.

| Metric | Observed |
| --- | --- |
| Reference app tests | 0–1s |
| Full harness journey | 4–5s |
| Task bundles generated | 7 |
| Bundled context size | 8816 bytes |
| Estimated bundled context tokens | 2322 |
| Unbundled context proxy tokens (spec + catalog + reference source) | 6638 |
| Capabilities verified against source | 4 |
| Modules in modular-monolith topology | 7 |
| Manual interventions during scripted journey | 0 |

The bundled context is 65% smaller than the unbundled proxy (2322 vs 6638
tokens). The proxy is the specification, capability catalog, and reference
source estimated with the harness's own estimator; it is not an agent token
count.

Reproduce:

```sh
cd reference/contract-hub
HARNESS=/path/to/axvora-harness ./journey.sh
HARNESS=/path/to/axvora-harness ./measure.sh
```

## Strategic targets

| Target | Status |
| --- | --- |
| Five minutes to first locally running application | Not claimed. The reference is a library whose tests run in about a second warm, but it is not a running server. |
| Fifteen minutes to first deployment on prepared infrastructure | Not demonstrated. No deployment tooling or prepared infrastructure was exercised. |

## Not measured

No controlled with/without-Harness agent comparison was run. Agent input and
output tokens, tool calls, incorrect API usage, first-pass compilation success
across the whole journey, and deployment readiness require recorded agent
sessions and a prepared baseline task; reporting them without that data would
be fabrication. What is measured above is deterministic and reproducible.

One real development finding is recorded: the reference app initially resolved
published `0.1.0` crates instead of the local `0.0.1` checkouts. `capability
verify` caught the version mismatch, and the project was pinned to the local
versions. This is the behavior the catalog is meant to provide.
