# Version policy

**Published baseline (crates.io + `v0.2.1` tags):** **`0.2.1`** (Stabilization &
Hardening). Consumers should install and depend on `0.2.1` until an authorized
`0.2.2` publication completes.

**Active engineering train:** **`0.2.2`** (Foundation Consolidation & Developer
Adoption). Harness goals and workflows for the coordinator program target the
`0.2.2` engineering train. Advancing product manifests and tags to `0.2.2`
requires Engineering GO **and** a separate Publication GO.

The crates.io releases `0.1.0` and `0.2.0` were premature and are preserved for
transparency; they are not authoritative and are never yanked without explicit
maintainer authorization.

Always pin the version explicitly (`axvora = "0.2.1"`,
`cargo install axvora-cli --version 0.2.1`) for published consumers. For
unreleased `0.2.2` engineering work, pin an explicit workspace git revision.

Canonical policy: `docs/release/version-policy.md` in the AXVORA coordinator
checkout.
