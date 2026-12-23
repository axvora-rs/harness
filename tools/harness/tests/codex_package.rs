#![allow(clippy::expect_used)]

use serde_json::Value;
use std::path::Path;

#[test]
fn shared_package_manifest_matches_codex_integration() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("plugins/axvora");
    let read = |path: &str| -> Value {
        serde_json::from_slice(&std::fs::read(root.join(path)).expect("package file"))
            .expect("valid JSON")
    };
    let shared = read("plugin.json");
    assert_eq!(shared["name"], "axvora");
    assert_eq!(shared["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(
        shared["extensions"]["com.openai"]["hooks"],
        "./hooks/hooks.json"
    );
    let mcp = read("mcp.json");
    assert_eq!(
        mcp["$schema"],
        "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json"
    );
    assert_eq!(mcp["mcpServers"]["axvora"]["type"], "stdio");
    assert_eq!(
        read("mcp.json")["mcpServers"]["axvora"]["command"],
        "axvora-harness"
    );
    assert!(read("hooks/hooks.json")["hooks"]["SessionStart"].is_array());
}
