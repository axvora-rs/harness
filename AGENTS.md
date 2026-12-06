# AXVORA Harness Repository Instructions

- Keep this repository independently buildable; do not add dependencies on
  sibling AXVORA repositories.
- The CLI operates on the current project root. Do not copy project-specific
  `.harness` state, credentials, or workstation paths into this repository.
- Preserve the file-based, local-first behavior and fail-closed verification
  contracts.
- Run `cargo fmt --all -- --check`, workspace checks, tests, Clippy, docs, and
  package validation for Rust changes.
