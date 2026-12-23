# AXVORA agent plugin

Portable [Agent Plugins](https://agent-plugins.org/) package for the AXVORA
Harness. It gives existing coding agents AXVORA workspace discovery, goal
recovery, task-scoped context, skill and MCP routing, collaboration, learning,
and verified handoff without replacing the agent.

```text
plugin.json                 Agent Plugins v1 manifest + org.axvora extension
.codex-plugin/plugin.json   Native Codex descriptor
mcp.json                    MCP server: axvora-harness mcp serve
hooks/hooks.json            Codex lifecycle hooks
opencode/                   OpenCode V2 adapter (thin, bounded)
schema/                     JSON Schema for the org.axvora extension
```

Install into a project with the harness CLI (never edits global config):

```sh
axvora-harness plugin install opencode
axvora-harness plugin install codex
axvora-harness plugin status opencode
axvora-harness plugin uninstall codex
```

The MCP endpoint requires a harness build with the `mcp` feature:

```sh
cargo install --path tools/harness --features mcp
```

Hooks are advisory context, not a security boundary. They run no model, touch
no network, trust no payload paths, and fail open. Authorization and
verification stay in the harness core.

See [agent plugins](../../docs/harness/agent-plugins.md) for architecture,
security evidence, verification, and upstream provenance.
