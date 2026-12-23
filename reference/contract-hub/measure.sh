#!/usr/bin/env bash
# Measure the harness-assisted reference journey. Reports observed numbers
# only; it makes no claim about unrun baseline comparisons.
set -euo pipefail
cd "$(dirname "$0")"

HARNESS="${HARNESS:-axvora-harness}"
VERSION="${AXVORA_VERSION:-0.0.1}"
seconds() {
    local start
    start=$(date +%s)
    "$@" >/dev/null 2>&1
    echo $(( $(date +%s) - start ))
}

app_seconds=$(seconds cargo test --quiet)
journey_seconds=$(seconds env HARNESS="$HARNESS" AXVORA_VERSION="$VERSION" ./journey.sh)

bundles=$(find .harness/context/tasks -name '*.md' | wc -l | tr -d ' ')
bundle_bytes=$(cat .harness/context/tasks/*.md | wc -c | tr -d ' ')
bundle_tokens=$("$HARNESS" --json spec tasks spec.md --version "$VERSION" \
    | awk -F': ' '/"estimated_context_tokens"/ { value=$2; gsub(/,/, "", value); sum += value } END { print sum + 0 }')
capabilities=$("$HARNESS" --json capability verify --version "$VERSION" \
    | awk -F': ' '/"checked"/ { value=$2; gsub(/,/, "", value); print value; exit }')
monolith_modules=$("$HARNESS" --json topology check \
    | awk -F': ' '/"modules"/ { value=$2; gsub(/,/, "", value); print value; exit }')

# Proxy for unbundled context: the specification, the catalog, and the
# reference source an agent would otherwise read. Uses the same estimator
# as the harness (max of characters/3.8 and words*1.3).
unbundled_tokens=$(cat spec.md .harness/capabilities.toml $(find src -name '*.rs') \
    | awk '{ chars += length($0) + 1; words += NF } END { c = chars / 3.8; w = words * 1.3; printf "%d", (c > w ? c : w) }')

cat <<EOF
| Metric | Observed |
| --- | --- |
| Reference app tests | ${app_seconds}s |
| Full harness journey | ${journey_seconds}s |
| Task bundles generated | ${bundles} |
| Bundled context size | ${bundle_bytes} bytes |
| Estimated bundled context tokens | ${bundle_tokens} |
| Unbundled context proxy tokens (spec + catalog + reference source) | ${unbundled_tokens} |
| Capabilities verified against source | ${capabilities} |
| Modules in modular-monolith topology | ${monolith_modules} |
| Manual interventions during scripted journey | 0 |
EOF
