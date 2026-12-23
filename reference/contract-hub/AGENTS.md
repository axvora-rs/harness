# Contract Hub reference application

This is a standalone AXVORA reference application. It is **not** part of the
Harness Cargo workspace and must not be imported by Harness core.

- Domain: `src/domain/` (customer, contract, invariants).
- Application: `src/application/` (ports, events, use cases).
- Infrastructure: `src/infrastructure/` (memory and SQLite repos, events,
  RBAC, health).
- Interface: `src/http/` (authenticated JSON API, RFC 9457 errors) and
  `src/main.rs` (composition root: config, logging, migrations, graceful
  shutdown).
- Real AXVORA contracts: `axvora-api`, `axvora-core`, `axvora-tenancy`,
  `axvora-authz`, `axvora-observability`.

## Build and test

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test

# Run the HTTP service (SQLite file, JSON logs, graceful shutdown).
CONTRACT_HUB_TOKENS=dev-token:acme:member cargo run
# GET /health/live /health/ready /metrics
# GET|POST /v1/customers /v1/contracts with `Authorization: Bearer dev-token`
```

The ecosystem root Cargo config patches AXVORA crates to local checkouts, so
this project resolves without path dependencies in its own manifest.

## Harness journey

`journey.sh` runs the full journey: capability verification, specification
validation, planning, task bundles, registry apply, task sync, recipe
validation/rendering/acceptance, and topology validation for modular,
independent, and hybrid deployments.

```sh
HARNESS=/path/to/axvora-harness ./journey.sh
```
