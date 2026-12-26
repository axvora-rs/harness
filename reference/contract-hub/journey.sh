#!/usr/bin/env bash
# Full AXVORA developer journey for the Contract Hub reference application.
set -euo pipefail
cd "$(dirname "$0")"

HARNESS="${HARNESS:-axvora-harness}"
VERSION="${AXVORA_VERSION:-0.0.1}"

step() {
    printf '\n=== %s ===\n' "$1"
}

step "specification validation"
"$HARNESS" spec check spec.md

step "implementation plan"
"$HARNESS" spec plan spec.md --version "$VERSION"

step "agent task bundles"
"$HARNESS" spec tasks spec.md --version "$VERSION" --out .harness/context/tasks

step "apply requirements (idempotent)"
"$HARNESS" spec apply spec.md
"$HARNESS" sync

step "capability verification against AXVORA source"
"$HARNESS" capability verify --version "$VERSION" --strict

step "recipe validation"
"$HARNESS" recipe check --version "$VERSION" --strict

step "recipe rendering and executable acceptance"
rm -rf generated/tenant-guard
"$HARNESS" recipe render tenant-guard --version "$VERSION" --into generated/tenant-guard
cargo test --manifest-path generated/tenant-guard/Cargo.toml --quiet

step "topology validation: modular monolith"
"$HARNESS" topology check

step "topology validation: independent services"
"$HARNESS" topology check .harness/topology.independent.toml

step "topology validation: hybrid"
"$HARNESS" topology check .harness/topology.hybrid.toml

step "quality gates"
"$HARNESS" check --tier fast
"$HARNESS" check --tier standard

printf '\njourney complete\n'
