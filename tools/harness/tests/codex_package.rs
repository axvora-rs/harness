#![allow(clippy::expect_used)]

use serde_json::Value;
use std::path::Path;

#[test]
fn native_codex_manifest_uses_the_shared_contract() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("plugins/axvora");
    let read = |path: &str| -> Value {
        serde_json::from_slice(&std::fs::read(root.join(path)).expect("package file"))
            .expect("valid JSON")
    };
    let native = read(".codex-plugin/plugin.json");
    let shared = read("plugin.json");
    assert_eq!(native["name"], shared["name"]);
    assert_eq!(native["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(native["version"], shared["version"]);
    assert_eq!(native["mcpServers"], "./mcp.json");
    assert_eq!(native["hooks"], "./hooks/hooks.json");
    assert_eq!(
        read("mcp.json")["mcpServers"]["axvora"]["command"],
        "axvora-harness"
    );
    assert!(read("hooks/hooks.json")["hooks"]["SessionStart"].is_array());
}
