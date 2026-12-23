//! Embedded plugin assets. The files under `harness/plugins/axvora/` are the
//! source of truth; embedding keeps installation offline and versioned with
//! the binary.

use serde_json::json;

/// One installable file.
pub struct Asset {
    /// Path relative to the client install directory.
    pub path: &'static str,
    pub content: &'static str,
}

/// Plugin identity from the shared manifest.
pub const PLUGIN_ID: &str = "axvora.harness";
/// Plugin version; kept in lockstep with the harness crate version.
pub const PLUGIN_VERSION: &str = env!("CARGO_PKG_VERSION");

/// OpenCode server adapter files.
pub const OPENCODE_ASSETS: &[Asset] = &[
    Asset {
        path: "package.json",
        content: include_str!("../../../../plugins/axvora/opencode/package.json"),
    },
    Asset {
        path: "server.ts",
        content: include_str!("../../../../plugins/axvora/opencode/server.ts"),
    },
    Asset {
        path: "bridge.ts",
        content: include_str!("../../../../plugins/axvora/opencode/bridge.ts"),
    },
];

/// Codex lifecycle hook document.
pub const CODEX_HOOKS: &str = include_str!("../../../../plugins/axvora/hooks/hooks.json");

/// Shared authoritative plugin manifest.
pub const PLUGIN_MANIFEST: &str = include_str!("../../../../plugins/axvora/plugin.json");

/// Portable MCP server declaration.
pub const MCP_CONFIG: &str = include_str!("../../../../plugins/axvora/mcp.json");

/// Ownership record written beside the installed files.
#[must_use]
pub fn owned_manifest() -> String {
    json!({
        "id": PLUGIN_ID,
        "version": PLUGIN_VERSION,
        "files": OPENCODE_ASSETS.iter().map(|asset| asset.path).collect::<Vec<_>>(),
    })
    .to_string()
}
