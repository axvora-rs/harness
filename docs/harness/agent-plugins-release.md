# Agent plugins v0.2.1 release evidence

| Field | Value |
|---|---|
| Candidate | `axvora-harness` v0.2.1 agent plugins |
| Harness revision | `939836ac39bd` plus the uncommitted hardening working tree |
| Source fingerprint | SHA-256 `e4f7db78cd25dc8880a1999420eda63ade17585af92d3d7cf1ff680cf598d137` over sorted `tools/harness/{src,tests,plugins}/**/*.{rs,ts,json,md}` |
| `harness/Cargo.toml` | `989893afc78ba0a0b8668e1b41b4cfa8c86e60940c2cf231c728d87554998b23` |
| `tools/harness/Cargo.toml` | `1adce7378404a11646f6f0fcd2e5c26e059f5f40e1dbcbc8f970f3ebd94d6964` |
| Snapshot date | 2026-12-23 |

The fingerprint is computed from the working tree, not a commit, because
publication, commits, and tags were not authorized. Recompute it before
releasing:

```sh
find harness/tools/harness/src harness/tools/harness/tests harness/tools/harness/plugins \
  -type f \( -name '*.rs' -o -name '*.ts' -o -name '*.json' -o -name '*.md' \) \
  | sort | xargs shasum -a 256 | shasum -a 256
```

## Upstream and client provenance

| Project | Revision | License | Client tested |
|---|---|---|---|
| [anomalyco/opencode](https://github.com/anomalyco/opencode) | `fc932c8cc17b4fe9120c5d5fa2b24de9ec6b6f06` | MIT | OpenCode 2.6.7 |
| [openai/codex](https://github.com/openai/codex) | `701284193c0e59dc5006adec215f11ea48d5fa13` | Apache-2.0 | Codex 0.179.0 |

Agent Plugins schema: `https://agent-plugins.org/schemas/1.0.0/plugin.schema.json`.
Only specifications, structure, and tests were read; no upstream source is
vendored.

## Commands and results

All commands ran against the fingerprint above unless noted.

| Gate | Command | Result |
|---|---|---|
| Format | `cargo fmt --all -- --check` | PASS |
| Strict Clippy | `cargo clippy -p axvora-harness --features mcp --all-targets -- -D warnings` | PASS |
| Default tests | `cargo test -p axvora-harness` | PASS |
| All-feature tests | `cargo test -p axvora-harness --all-features` | PASS (clean rerun; see the matrix note) |
| MCP-feature tests | `cargo test -p axvora-harness --features mcp` | PASS, repeated 3x |
| Ecosystem matrix | `just verify-local` from the coordinator | fmt/check/clippy ran for all 12 repos; the harness `plugin_stdio` suite reported one failure whose test name was lost to output truncation |
| Flake investigation | current `plugin_stdio` binary, 50 sequential + 80 concurrent runs | PASS, 0 failures; a week-old pre-guard binary reproduces a `node` spawn failure, so the matrix failure is consistent with a stale artifact, not current source |
| Feature matrix | `cargo check` for default, `mcp`, `mcp-http`, `acp`, `ollama`, `unsloth`, `mcp,mcp-http,acp`, all features | PASS |
| Architecture | `cargo test --test architecture` (inside the suite) | PASS; every source file <= 400 lines |
| Security audit | `cargo audit` | PASS, 0 vulnerabilities |
| Dependency policy | `cargo deny check` | PASS (advisories, bans, licenses, sources) |
| Documentation | `check_docs.py --impact --strict harness` | PASS |
| Lifecycle gate | `check_lifecycle.py` | PASS |
| Package | `cargo package --allow-dirty --no-verify` | PASS, 339 files |
| Independent install | extract the `.crate`, `cargo install --path ... --features mcp --offline` | PASS; all three binaries installed; MCP `ping` answered |
| OpenCode compatibility | OpenCode 2.6.7, isolated HOME/XDG, loopback stub provider | PASS: plugin activated, context injected, MCP connected (30 tools), `axvora-devops` skill discovered, exit 0 |
| Codex compatibility | Codex 0.179.0, isolated `CODEX_HOME`, local Agent Plugins marketplace and `.codex/hooks.json` paths | PASS: `SessionStart` and `UserPromptSubmit` dispatched; hook trust enforced without bypass |
| Memory/CPU | `/usr/bin/time -l` on one hook and one MCP session | 13.8 MiB / 12.1 MiB max RSS; 0.03 s and <0.01 s real time; negligible CPU |

## Findings

- Fixed: MCP adapter lost the caller's agent identity when a tool reopened the
  store, allowing shared sessions and duplicate goal-lease acquisition.
- Fixed: Codex hook output contract emitted `additionalContext` for events that
  reject it; the hook document also requested invalid limits.
- Fixed: installation had no lock, no genuine rollback, and uninstall doubled
  as rollback. It now locks, snapshots, hash-checks, and refuses to overwrite
  concurrent edits.
- Not confirmed: one `plugin_stdio` failure appeared in the ecosystem matrix. The
  current test binary passed 50 sequential and 80 concurrent reruns, and a
  week-old pre-guard binary reproduces a `node` spawn failure when Node is
  absent. No source defect is confirmed; use a clean build for the release
  matrix.
- Tool audit: 30 tools, ~8.9 KiB catalog, no removals; overlaps are
  progressive-disclosure layers. OpenCode Code Mode exposed 12 tools to the
  model in the measured run rather than 30 MCP schemas.

## Decision

**GO** for the v0.2.1 release process, with these limitations:

- No live model inference was run; no inference budget was authorized.
- OpenCode and Codex compatibility was verified with stub or auth-failing
  endpoints that exercise lifecycle, context, MCP, and skill behavior only.
- `--agent` is a local identity selector, not a cryptographic credential.
- Codex hook trust approval remains a per-user action.
- The MCP server requires a build with the `mcp` feature.

**HOLD** only on anything requiring live inference or publication, which needs
separate authorization.
