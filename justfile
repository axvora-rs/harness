set shell := ["bash", "-euo", "pipefail", "-c"]

harness *args:
    axvora-harness {{args}}

harness-init:
    axvora-harness init
harness-sync:
    axvora-harness sync
harness-status:
    axvora-harness status
harness-status-json:
    axvora-harness --json status
harness-next:
    axvora-harness next
harness-context:
    axvora-harness context
harness-check:
    axvora-harness check --tier fast
harness-check-standard:
    axvora-harness check --tier standard
harness-check-security:
    axvora-harness check --tier security
harness-complete:
    axvora-harness task complete
harness-review:
    axvora-harness review
harness-review-pass:
    axvora-harness review --pass
harness-verify:
    axvora-harness verify
harness-verify-dry-run:
    axvora-harness verify --dry-run
harness-verify-gate gate:
    axvora-harness verify --gate {{gate}}
harness-doctor:
    axvora-harness doctor
harness-doctor-json:
    axvora-harness --json doctor
harness-evaluate:
    axvora-harness evaluate
harness-audit:
    axvora-harness audit
harness-audit-json:
    axvora-harness --json audit
harness-release-check:
    axvora-harness release-check
harness-release-check-gates:
    axvora-harness release-check --run-gates
harness-resume:
    axvora-harness resume
harness-handoff:
    axvora-harness handoff
harness-gc:
    axvora-harness gc
harness-retry task:
    axvora-harness task retry {{task}}
harness-retry-reset task:
    axvora-harness task retry {{task}} --reset
harness-block task kind reason:
    axvora-harness task block {{task}} --kind {{kind}} --reason {{quote(reason)}}
harness-unblock target:
    axvora-harness task unblock {{target}}
harness-evidence:
    axvora-harness evidence list
harness-evidence-task task:
    axvora-harness evidence list {{task}}
harness-evidence-show id:
    axvora-harness evidence show {{id}}

context-init:
    axvora-harness context init
context-index:
    axvora-harness context index
context-update:
    axvora-harness context update
context-status:
    axvora-harness context status
context-status-json:
    axvora-harness --json context status
context-query query:
    axvora-harness context query {{quote(query)}}
context-map lod="0":
    axvora-harness context map {{lod}}
context-impact target:
    axvora-harness context impact {{quote(target)}}
context-task *task:
    axvora-harness context task {{task}}
context-compact:
    axvora-harness context compact
context-usage:
    axvora-harness context usage
context-benchmark:
    axvora-harness context benchmark
context-doctor:
    axvora-harness context doctor
context-doctor-json:
    axvora-harness --json context doctor
context-evaluate:
    axvora-harness context evaluate

capability-list:
    axvora-harness capability list

capability-show id:
    axvora-harness capability show {{id}}

capability-resolve version *tags:
    axvora-harness capability resolve --version {{version}} {{tags}}

capability-verify:
    axvora-harness capability verify

topology-show:
    axvora-harness topology show

topology-check:
    axvora-harness topology check

recipe-list:
    axvora-harness recipe list

recipe-check:
    axvora-harness recipe check

spec-check path:
    axvora-harness spec check {{path}}

spec-plan path:
    axvora-harness spec plan {{path}}

spec-tasks path:
    axvora-harness spec tasks {{path}}

spec-apply path:
    axvora-harness spec apply {{path}}

learn *args:
    axvora-harness learn {{args}}

learn-recall *args:
    axvora-harness learn recall {{args}}

learn-curator:
    axvora-harness learn curator

learn-metrics:
    axvora-harness learn metrics

collab *args:
    axvora-harness collab {{args}}

collab-status:
    axvora-harness collab status
