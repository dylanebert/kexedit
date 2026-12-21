#!/usr/bin/env bash
set -euo pipefail

if [[ ${1:-} == --full ]]; then
    plan=$(bash checks.sh plan)
else
    upstream='@{upstream}'
    base=$(git merge-base "${1:-$upstream}" HEAD 2>/dev/null) || base=
    plan=$(bash checks.sh plan-local "$base" HEAD)
fi
# The planner emits only fixed tier names.
bash checks.sh run-local $plan
