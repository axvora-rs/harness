# Agent plugins release evidence

Release decisions apply to the exact source fingerprint recorded by the
coordinator, not to the current working tree. Find the candidate revisions,
gate commands, logs, native client results and limitations in
`release/evidence/agent-plugins-v0.2.1-r5/` at the ecosystem root.

Before release, recompute the fingerprint using the recorded procedure and
review the gate results. A changed fingerprint requires a new candidate and
new verification. A passing local matrix does not authorize publication.

Native hook trust remains a user decision. Live inference, client credentials,
commits, tags and publication require separate authorization. The MCP server
requires the harness `mcp` feature. Local processes under the same OS account
share access to local state; the harness is not an OS security boundary.
