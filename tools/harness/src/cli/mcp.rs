//! `mcp` command: serve the harness MCP adapter over stdio.

use crate::error::{HarnessError, Result};
use crate::store::Harness;

/// Serve line-delimited JSON-RPC MCP on stdin/stdout.
pub fn serve(h: &Harness) -> Result<()> {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    crate::mcp_server::serve_stdio(
        h.root(),
        crate::mcp_server::manifest(),
        stdin.lock(),
        stdout.lock(),
    )
    .map_err(|error| HarnessError::State(format!("mcp stdio failed: {error}")))
}
