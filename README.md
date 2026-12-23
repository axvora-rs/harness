# AXVORA Engineering Harness

The AXVORA Engineering Harness is a local, file-based Rust CLI for task
coordination, bounded context assembly, quality gates, and verification
evidence. The default build needs no LLM service. Its state is created in the
project where you run it.

The optional `ollama` and `unsloth` features enable bounded, loopback-only
clients for Ollama and Unsloth. Select the backend, endpoint, API key and model
alias mapping in configuration; common chat, generation, embeddings and typed
decisions use the same caller APIs. Unsloth-only missing runtime metadata is
reported as a typed unsupported capability. The harness does not start either
service or send requests to cloud providers.

See [Local provider support](docs/harness/local-ollama.md) for APIs, limits,
usage, and the current runtime validation status. Provider-neutral agent
runtime discovery, capability-based routing, and recorded execution are
documented in [agent runtimes](docs/harness/agent-runtime.md); OpenCode is one
adapter, and inference providers are not agent runtimes. Portable OpenCode and
Codex packaging, the harness MCP server, and lifecycle hooks are documented in
[agent plugins](docs/harness/agent-plugins.md).

## Build and install locally

```sh
cargo fmt --all -- --check
cargo test --workspace
cargo install --path tools/harness
```

Build with both local provider adapters using
`cargo install --path tools/harness --features 'ollama unsloth'`.

Run `axvora-harness init` from a project root to create the harness files there.
The command never overwrites existing files. Alternatively, call this checkout's
Justfile from the managed project with `just --justfile
/path/to/harness/justfile --working-directory . harness-init`. Then use
`axvora-harness --help` or the
[quickstart](docs/harness/quickstart.md).

Capability discovery and turning a business specification into validated
requirements are documented in
[capability discovery and business specifications](docs/harness/specification.md).
Reusable recipes, deployment topology validation, and the verified reference
journey are documented in [recipes](docs/harness/recipes.md),
[topology](docs/harness/topology.md), and
[reference journey](docs/harness/reference-journey.md).

## Repository layout

- `tools/harness/`: Rust library and CLI package.
- `docs/harness/`: architecture, setup, operation, and security guidance.
- `justfile`: shortcuts for the CLI and its context commands.

Project-specific quality gates, requirements, prompts, and evidence belong in
the consuming project. This repository does not include AXVORA monorepo task
state.

## Support & community

- Questions and ideas: [GitHub Discussions on axvora](https://github.com/axvora-rs/axvora/discussions)
- Bugs and docs fixes: reporting guidance in the [axvora repository](https://github.com/axvora-rs/axvora/blob/master/CONTRIBUTING.md#reporting-bugs); please check the repository-local `AGENTS.md` and the [contribution guide](https://github.com/axvora-rs/axvora/blob/master/CONTRIBUTING.md) first.
- Security issues: follow the [security policy](https://github.com/axvora-rs/axvora/blob/master/SECURITY.md); do not open a public issue with exploit details.


## License

Apache-2.0. See [LICENSE](LICENSE).

## Release notes

See [CHANGELOG.md](CHANGELOG.md) for version changes.
