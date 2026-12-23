# Security documentation

Purpose: route harness security knowledge - threats, trust boundaries, controls,
and limitations - and the standards and verification behind it.

- **Section authority:** harness-specific threat model and security guidance.
  Cross-repository security policy remains coordinator-owned; this section does
  not restate it (DA-O1).
- **Parent index:** [docs/index.md](../index.md).

## Documents

- [Threat model](threat-model.md) - assets, trust boundaries, STRIDE threats and
  controls, residual risks, and review date.

## Related standards and guidance

- [SECURITY.md](../../SECURITY.md) - vulnerability disclosure and the dependency
  exception register for this repository.
- [Harness security](../harness/security.md) - security-sensitive behavior and
  the trusted/untrusted input model.
- [Error handling](../harness/error-handling.md) - source-preserving error
  discipline.
- [AGENTS.md](../../AGENTS.md) - repository instructions for contributors and
  agents.
- AXVORA documentation architecture (coordinator layer) - defines the security
  documentation requirements (DA-V3, capability trigger "Security boundary").
- `axvora` framework documentation:
  [docs/index.md](https://github.com/axvora-rs/axvora/blob/master/docs/index.md) - unreleased.

## Implementation sources

- `tools/harness/src/sandbox.rs` - platform confinement backends.
- `tools/harness/src/plugin_policy.rs` - allowlist and capability checks.
- `tools/harness/src/plugin_stdio.rs` - plugin process boundary.
- `tools/harness/src/learning/` and `tools/harness/src/collaboration/` - stored
  data redaction and message-origin controls.

## Verification sources

Tests that exercise security controls, cited by path and name:

- `tools/harness/tests/plugin_stdio.rs`: `policy_denies_non_allowlisted_program_without_spawning`,
  `sandboxed_plugin_write_and_network_are_denied`, `landlock_sandbox_confines_read_write_and_network`,
  `sandbox_with_missing_path_fails_closed`.
- `tools/harness/tests/plugin_cli.rs`: `cli_plugin_is_sandboxed_by_default`,
  `cli_symlink_to_non_allowlisted_binary_is_denied_and_never_starts`.
- `tools/harness/tests/learning_security.rs`: `agents_cannot_approve_their_own_knowledge`,
  `skill_apply_refuses_a_symlink_escape`, `validation_fails_closed_without_existing_evidence`.
- `tools/harness/tests/collaboration_security.rs`: `messages_are_data_and_cannot_change_policy_or_learning`,
  `message_origin_is_the_current_session_not_caller_supplied`.

These tests were not executed during this documentation wave; see
[implementation-status.md](../implementation-status.md) for the recorded
verification status (DA-V4).

## Known limitations

- On macOS, only writes and network are confined; read confinement is not
  claimed.
- Linux sandbox runtime behavior is documented as container-verified; repository
  tests are compile-check only on this host.
- Gate commands from trusted configuration and the configured OpenCode binary
  are operator-trusted and unsandboxed.
- The harness executes arbitrary developer commands by design and must not be
  exposed to untrusted users.
