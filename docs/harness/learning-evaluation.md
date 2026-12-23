# Continuous-Learning Evaluation Protocol

Status: **BLOCKED**. No multi-session coding-agent runtime with a fixed model
configuration and budget was available in this environment, so no A/B/C results
are reported. `learn evaluate` is implemented and tested against real report
data, but running the experiment requires actual agent sessions.

## Configurations

| Id | Configuration |
| --- | --- |
| A | Existing coding agent without Harness |
| B | Existing coding agent with Harness, learned knowledge disabled |
| C | Existing coding agent with Harness and validated learned knowledge |

All three use the same repository revision, model, temperature/tool settings,
prompt, requirements, acceptance tests, and time/token budget. Only the
knowledge configuration differs.

## Scenarios

At least one task per area, with acceptance tests owned by the project:

1. Customer management.
2. Contract management.
3. Authentication and authorization.
4. Multi-tenancy.
5. Database integration.
6. Domain events.
7. Modular application architecture.

Each scenario starts from an identical clean checkout and fresh agent session.
Each configuration runs the same scenario at least three times when budget
allows; report the median and the raw trials.

## Metrics

Per task:

- verified completion (acceptance tests pass);
- development time (wall clock to verified completion);
- actual input and output tokens reported by the agent runtime;
- learning overhead tokens (contracts, extraction, validation, curation);
- repeated errors (same error class twice);
- tool calls;
- first-pass compilation success;
- manual interventions;
- skills reused (artifact ids retrieved and applied);
- knowledge retrieval precision (applied / retrieved);
- incorrect AXVORA API usage (capability/API mismatch found in review or
  compile errors).

Cost accounting includes learning, validation, curation, and knowledge
maintenance, not only the final implementation turn.

## Run report

`learn evaluate --baseline <json> --treatment <json>` consumes:

```json
{
  "label": "C",
  "tasks": [
    {
      "id": "customer-create",
      "completed": true,
      "repeated_errors": 0,
      "api_checks": 12,
      "api_errors": 1,
      "first_pass_compile": true,
      "tokens": 42000,
      "tool_calls": 31,
      "duration_secs": 640,
      "manual_interventions": 1,
      "regressions": 0,
      "skills_reused": 2
    }
  ],
  "learning": {
    "extracted_artifact_ids": ["KB-10"],
    "persisted_artifact_ids": ["KB-1", "KB-10"],
    "retrieved_artifact_ids": ["KB-1", "KB-10"],
    "applied_artifact_ids": ["KB-1"],
    "overhead_tokens": 1800
  }
}
```

The analyzer pairs tasks by id, refuses mismatched task sets, reports metrics
that are undefined in one run as not comparable, and requires the mechanism
chain (applied artifacts were retrieved and persisted) before it will say
`improved` or `regressed`. It never infers a learning benefit from a
correlation alone.

## Procedure

1. Freeze the repository revision and dependency lockfiles.
2. Prepare the Harness state for B and C from the same revision.
3. Run A on every scenario and trial; collect the run reports.
4. Run B and C with the same agent/model budget.
5. For C, only use knowledge that passed validation and human approval.
6. Analyze A vs B (Harness overhead), B vs C (learning benefit), and A vs C
   (total effect).
7. Inspect per-task traces for regressions and report every non-improvement.
8. Archive raw reports with the revision and configuration used.

## Why this is blocked here

The implementation environment has no stable multi-session agent configuration,
model budget, or isolated checkout matrix for the three configurations. Running
the experiment in this session would not be reproducible and could produce
misleading numbers. The honest result is BLOCKED; no improvement is claimed.
