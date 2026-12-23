# Business specification: Contract Hub

## Goal

Tenants manage their customers and contracts with strict tenant isolation,
deny-by-default authorization, observable health, and domain events that other
components can react to.

## Capabilities

- tenancy
- authorization
- observability
- service-identity

## Requirement CH-001: Customer management

Priority: P1
Tags: tenancy, domain
Capabilities: tenancy
Gates: fmt, test, clippy
Required level: integration
Implementation: src/domain/customer.rs, src/application/service.rs, src/infrastructure/memory.rs

### Description

Create and list customers for the caller's tenant only.

### Acceptance

- Customers are tenant-owned and stored under (tenant, id).
- Listing customers never returns another tenant's records.
- A customer name must not be empty.

## Requirement CH-002: Contract management

Priority: P1
Tags: tenancy, authorization, domain
Capabilities: tenancy, authorization
Gates: fmt, test, clippy
Required level: integration
Implementation: src/domain/contract.rs, src/application/service.rs

### Description

Create and list contracts for a customer in the caller's tenant.

### Acceptance

- A contract can only reference a customer in the caller's tenant.
- A contract value must be greater than zero.
- Listing contracts validates every returned record against the active tenant.

## Requirement CH-003: Authentication and authorization

Priority: P0
Tags: auth, security
Capabilities: authorization
Gates: fmt, test, clippy
Required level: integration
Implementation: src/infrastructure/authz.rs, src/http/auth.rs

### Description

Authorize every use case through AXVORA's deny-by-default policy.

### Acceptance

- Anonymous subjects are denied.
- A member may create customers and contracts and read contracts.
- A denied request returns an explicit unauthorized error.

## Requirement CH-004: Tenant isolation

Priority: P0
Tags: tenancy, security
Capabilities: tenancy, authorization
Gates: fmt, test, clippy
Required level: integration
Implementation: src/application/service.rs, src/infrastructure/memory.rs, src/infrastructure/sqlite.rs, src/http/router.rs

### Description

Enforce tenant boundaries at both the use-case and persistence boundaries.

### Acceptance

- Every tenant-owned record is checked with the tenancy guard before return or mutation.
- A record from another tenant is never returned.

## Requirement CH-005: Persistence ports and adapters

Priority: P2
Tags: architecture, persistence
Gates: fmt, test, clippy
Required level: unit
Implementation: src/application/ports.rs, src/infrastructure/memory.rs, src/infrastructure/sqlite.rs

### Description

Keep persistence behind application ports so providers can change independently.

### Acceptance

- Repositories are keyed by (tenant, id).
- Every adapter implements an application port.
- Domain and application layers name no storage provider.

## Requirement CH-006: Domain events and notifications

Priority: P2
Tags: events, notifications
Gates: fmt, test, clippy
Required level: unit
Implementation: src/application/events.rs, src/infrastructure/events.rs, src/infrastructure/sqlite.rs

### Description

Publish business facts and keep notifications optional.

### Acceptance

- Creating a customer or contract publishes one domain event.
- Notifications are best-effort and never change the use-case result.

## Requirement CH-007: Health and observability

Priority: P1
Tags: observability, health
Capabilities: observability, service-identity
Gates: fmt, test, clippy
Required level: integration
Implementation: src/infrastructure/health.rs, src/http/router.rs

### Description

Expose readiness and metrics without a mandatory exporter.

### Acceptance

- Readiness is healthy after startup.
- Metrics render in Prometheus text exposition format.
- The service identity is validated rather than hardcoded blindly.

## Requirement CH-008: HTTP interface and runtime lifecycle

Priority: P1
Tags: http, runtime, security
Capabilities: tenancy, authorization, observability
Gates: fmt, test, clippy
Required level: integration
Implementation: src/http/router.rs, src/http/auth.rs, src/main.rs

### Description

Serve the use cases over HTTP with authenticated identity, explicit health
endpoints, structured logs, and graceful shutdown.

### Acceptance

- Requests without a valid bearer token are refused with RFC 9457 problem details.
- The request tenant is taken from the authenticated subject, never from the body.
- Liveness, readiness, and metrics endpoints are exposed without authentication.
- SIGTERM drains the server and exits successfully.

## Requirement CH-009: Contract activation

Priority: P1
Tags: domain, authorization, events
Capabilities: authorization, tenancy
Gates: fmt, test, clippy
Required level: integration
Implementation: src/domain/contract.rs, src/application/service.rs, src/infrastructure/memory.rs, src/infrastructure/sqlite.rs, src/http/router.rs

### Description

Activate a draft contract in the caller's tenant and publish the fact.

### Acceptance

- Activation requires an authorized subject and a contract in the caller's tenant.
- The persisted status becomes active in both memory and SQLite adapters.
- A `contract.activated` domain event is recorded.
- A contract from another tenant is reported as not found.
