# Harness configuration

`.harness/config.toml` controls execution limits and agent adapters.

```toml
schema = 1
project = "AXVORA"

[execution]
default_timeout_secs = 1800   # gate timeout when the gate declares none
max_attempts = 3             # attempt budget per task
lease_secs = 3600            # task lease duration
max_tasks_per_session = 20   # completed tasks before a handoff is required
lock_timeout_ms = 10000      # wait for the harness lock
stale_lock_secs = 300        # break a lock older than this

[evidence]
retention_days = 90          # gc retention for verified-task evidence
output_tail_lines = 80      # captured output kept per evidence record

[agents.codex]
entrypoint = "AGENTS.md"
resume = "just harness-resume"

[agents.opencode]
entrypoint = "AGENTS.md"
resume = "just harness-resume"
```

Agent runtime, model alias, routing, and workflow sections (`[runtimes]`,
`[models]`, `[routing]`, `[workflows]`) extend this same file; see
[agent runtimes](agent-runtime.md) for the full schema and precedence.

## Behavior

- Configuration is read when a harness command opens the repository. Restart the
  command after editing it.
- `max_tasks_per_session` is enforced by `harness next` / `task start`. When the
  budget is reached, write a handoff and start a new session.
- `stale_lock_secs` protects against a crashed process that left `.harness/.lock`.
  Do not delete a fresh lock manually.
- Agent entries are descriptive adapters. They never configure hooks the agent
  does not support; see [agent adapters](agent-adapters.md).

## Environment

The harness reads no secrets. Gate commands inherit the process environment, and
captured output is redacted before it is stored (see [security](security.md)).
