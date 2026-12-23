# Harness threat model

**Component:** `harness`
**Parent model:** [../../../THREAT_MODEL.md](../../../THREAT_MODEL.md)

## Assets

- Commands executed on the operator workstation.
- External plugin programs and their filesystem/network access.
- Stored evidence, lessons and handoffs under `.harness/`.
- Secrets appearing in command output or learning data.
- Workstation paths and environment.

## Trust boundaries

- Trusted: `.agents/policies/`, `.harness/*.toml`, `AGENTS.md`, repository code.
- Untrusted: issue text, PR comments, downloaded files, tool output, web pages,
  external skill instructions (`harness/docs/harness/security.md`).
- External plugins are untrusted code crossing into the OS.

## Threats and controls

| STRIDE | Threat | Implemented control | Evidence |
|---|---|---|---|
| Elevation | Plugin escapes confinement | macOS Seatbelt profile denies network and confines writes; Landlock backend on Linux; fail-closed on unsupported platform/policy/path | `macos_profile_denies_network_and_confines_writes`, `macos_profile_rejects_unencodable_paths`, `missing_path_is_invalid`, `harness/docs/harness/security.md` |
| Elevation | Arbitrary plugin admitted | Allowlist denies by default; unresolvable program denied; required capabilities must be advertised | `empty_allowlist_denies_everything`, `unresolvable_program_is_denied`, `required_capabilities_must_be_advertised` |
| Information disclosure | Secrets in stored learning/evidence | Secret, private-key, email and home-path redaction; bidi controls stripped; fields bounded | `secrets_are_redacted`, `private_keys_and_emails_are_removed`, `bidi_controls_are_stripped`, `long_fields_are_bounded`, `home_paths_lose_the_user_segment` |
| Tampering | Untrusted input overrides policy or approves escalation | Documented trust model; untrusted input never overrides policy or grants permissions | `harness/docs/harness/security.md` |
| Denial of service | Unbounded execution | Gate timeouts, task attempt budgets, session completion budgets | `harness/docs/harness/security.md` |

## Residual risks / gaps

- On macOS, read confinement is not claimed (reads are broad); only writes and
  network are confined.
- Only external plugin spawns are sandboxed. Gate commands from trusted config
  and the configured OpenCode binary are operator-trusted and unsandboxed.
- Linux sandbox runtime verification is documented as container-verified;
  repository tests are compile-check only on this host.
- The harness executes arbitrary developer commands by design and must not be
  exposed to untrusted users (root model E3).

**Reviewed:** 2026-12-22
