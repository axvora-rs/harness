---
name: axvora-tenancy-guard
description: Enforce AXVORA tenant isolation at use-case and persistence boundaries.
capabilities: tenancy
since: 0.0.1
---
# AXVORA tenancy guard

- Take the active tenant from `TenantContext`, never from a request body.
- Call `ensure_tenant` before returning or mutating a tenant-owned record.
- Scope repository reads and writes by tenant; do not filter in memory after
  an unscoped query.
- Treat a cross-tenant record as an error, not an empty result.
- Test both the same-tenant path and the cross-tenant rejection.
