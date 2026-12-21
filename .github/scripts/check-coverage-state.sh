#!/usr/bin/env bash
# Exercise the exact inline status step. The write-enabled job never checks out code.
set -euo pipefail
[[ ${1:-} == --self-test ]]
cd "$(dirname "$0")/.."
workflow=workflows/coverage.yml
grep -Fq 'if: ${{ !cancelled() }}' "$workflow"
grep -Fq "if: steps.head.outputs.current == 'true'" "$workflow"
grep -Fq "needs.gate.outputs.uploaded == 'success'" "$workflow"
grep -Fq 'MEASUREMENT: ${{ needs.measure.result }}' "$workflow"
step=$(awk '/id: result$/ {ready=1} ready && /run: \|/ {body=1;next}
    body && /^      - / {exit} body {print substr($0,11)}' "$workflow")
head_step=$(awk '/id: head$/ {ready=1} ready && /run: \|/ {body=1;next}
    body && /^      - / {exit} body {print substr($0,11)}' "$workflow")
[[ -n $step && -n $head_step ]]
tmp=$(mktemp -d)
trap 'rm -f "$tmp/status" "$tmp/output" "$tmp/summary"; rmdir "$tmp"' EXIT
export GITHUB_OUTPUT="$tmp/output" GITHUB_STEP_SUMMARY="$tmp/summary" GITHUB_REPOSITORY=fixture/repo
export GITHUB_SHA=abc GITHUB_SERVER_URL=https://example.invalid GITHUB_RUN_ID=1
gh() {
  if [[ $* == *commits/main* ]]; then echo "$tip"; else echo "$*" > "$tmp/status"; fi
}
check() {
  MEASUREMENT=$1 COVERED=$2 TOTAL=$3
  : > "$tmp/status"
  : > "$GITHUB_OUTPUT"
  set +e
  (eval "$step") >/dev/null
  rc=$?
  set -e
  grep -Fq 'repos/fixture/repo/statuses/abc' "$tmp/status"
  grep -Fq "context=coverage -f state=$4" "$tmp/status"
  if [[ $4 == error ]]; then
    [[ $rc != 0 && ! -s $GITHUB_OUTPUT ]]
    ! grep -q '%' "$tmp/status" || exit 1
  else
    [[ $rc == 0 ]]
    grep -Fxq "state=$4" "$GITHUB_OUTPUT"
  fi
}
check success 86 100 success
check success 85 100 failure
check failure 95 100 error
check skipped '' '' error
check success 2 1 error
check success -1 1 error
check success 0 0 error
check success 1000000000000000000 1000000000000000000 error
for tip in old abc; do
  : > "$GITHUB_OUTPUT"
  eval "$head_step"
  if [[ $tip == abc ]]; then grep -Fxq current=true "$GITHUB_OUTPUT"; else [[ ! -s $GITHUB_OUTPUT ]]; fi
done
echo 'Coverage controls passed'
