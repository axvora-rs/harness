# AXVORA Engineering Harness

The AXVORA Engineering Harness is a local, file-based Rust CLI for task
coordination, bounded context assembly, quality gates, and verification
evidence. It has no service or LLM requirement. Its state is created in the
project where you run it.

## Build and install locally

```sh
cargo fmt --all -- --check
cargo test --workspace
cargo install --path tools/harness
```

Run `axvora-harness init` from a project root to create the harness files there.
The command never overwrites existing files. Alternatively, call this checkout's
Justfile from the managed project with `just --justfile
/path/to/harness/justfile --working-directory . harness-init`. Then use
`axvora-harness --help` or the
[quickstart](docs/harness/quickstart.md).

## Repository layout

- `tools/harness/`: Rust library and CLI package.
- `docs/harness/`: architecture, setup, operation, and security guidance.
- `justfile`: shortcuts for the CLI and its context commands.

Project-specific quality gates, requirements, prompts, and evidence belong in
the consuming project. This repository does not include AXVORA monorepo task
state.

## License

Apache-2.0. See [LICENSE](LICENSE).
