//! ACP v1 stdio agent server (feature `acp`): reads JSON-RPC lines on
//! stdin, writes responses on stdout, one `AcpAgent` session state for
//! the process lifetime. Prompt execution is bounded/deterministic
//! (echo chunk + `end_turn`) — see `docs/harness/research.md`.

#[cfg(not(feature = "acp"))]
fn main() {
    eprintln!("axvora-acp-agent: built without the acp feature");
    std::process::exit(2);
}

#[cfg(feature = "acp")]
fn main() {
    use std::io::{BufRead, Write};

    use axvora_harness::acp::AcpAgent;
    use axvora_harness::contracts::{Capability, CapabilityManifest};

    let manifest =
        CapabilityManifest::new([Capability::SessionRecovery, Capability::MultimodalInput]);
    let mut agent = AcpAgent::new(manifest);
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        for response in agent.handle(&line) {
            let _ = writeln!(stdout, "{response}");
            let _ = stdout.flush();
        }
    }
}
