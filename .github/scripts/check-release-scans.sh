#!/usr/bin/env bash
# Refuse incomplete or superseded push evidence before entering a signing job.
set -euo pipefail
cd "$(dirname "$0")"
select_run() {
  jq -er --arg sha "$COMMIT_SHA" --arg ref "${1:-main}" --arg absent "${2:-reject}" '
    .workflow_runs | map(select(.head_branch == $ref and .event == "push" and .head_sha == $sha))
    | if length == 0 and $absent == "allow" then "absent" else
      max_by(.run_number) | select(.status == "completed" and .conclusion == "success")
    | .id | select(type == "number" and . > 0) end'
}

if [[ ${1:-} == --self-test ]]; then
  COMMIT_SHA=fixture
  good='{"workflow_runs":[{"head_branch":"main","event":"push","head_sha":"fixture","status":"completed","conclusion":"success","id":123,"run_number":2}]}'
  test "$(select_run <<< "$good")" = 123
  for edit in '.workflow_runs = []' '.workflow_runs[0].head_sha = "other"' \
    '.workflow_runs[0].head_branch = "other"' '.workflow_runs[0].event = "workflow_dispatch"' \
    '.workflow_runs[0].status = "queued"' '.workflow_runs[0].conclusion = "failure"' \
    '.workflow_runs[0].conclusion = "skipped"' \
    '.workflow_runs += [.workflow_runs[0] | .run_number = 3 | .conclusion = "failure"]'; do
    if jq "$edit" <<< "$good" | select_run >/dev/null; then exit 1; fi
  done
  both=$(jq '.workflow_runs += [.workflow_runs[0] | .head_branch="v1" | .id=124]' <<< "$good")
  test "$(select_run v1 <<< "$both")" = 124
  test "$(select_run main allow <<< '{"workflow_runs":[]}')" = absent
  for state in failure skipped cancelled; do
    bad=$(jq --arg state "$state" '.workflow_runs[1].conclusion=$state' <<< "$both")
    test "$(select_run main <<< "$bad")" = 123
    if select_run v1 <<< "$bad" >/dev/null; then exit 1; fi
    if jq --arg state "$state" '.workflow_runs[0].conclusion=$state' <<< "$both" | select_run main allow >/dev/null; then exit 1; fi
  done
  if jq '.workflow_runs[1].status="queued"' <<< "$both" | select_run v1 >/dev/null; then exit 1; fi
  for workflow in dependency-audit.yml semgrep.yml gitleaks.yml coverage.yml; do
    if [[ $workflow == dependency-audit.yml ]]; then
      jobs='["RustSec vulnerability audit (cargo-audit)","License & ban policy audit (cargo-deny)"]'
    elif [[ $workflow == coverage.yml ]]; then
      jobs='["Measure Rust workspace line coverage","Publish and enforce Rust workspace coverage","Deploy the main coverage badge"]'
    elif [[ $workflow == gitleaks.yml ]]; then
      jobs='["Gitleaks secret scan"]'
    else
      jobs='["Semgrep SAST (Rust & Workflows)"]'
    fi
    payload=$(jq '{total_count:length,jobs:map({name:.,status:"completed",conclusion:"success"})}' <<< "$jobs")
    jq -e --arg mode "$workflow" -f check-release-jobs.jq <<< "$payload" >/dev/null
    if [[ $workflow == coverage.yml ]]; then
      tag_jobs=$(jq '.jobs[2].conclusion="skipped"' <<< "$payload")
      jq -e --arg mode coverage-tag -f check-release-jobs.jq <<< "$tag_jobs" >/dev/null
      if jq -e --arg mode coverage.yml -f check-release-jobs.jq <<< "$tag_jobs" >/dev/null; then exit 1; fi
      if jq '.jobs[1].conclusion="skipped"' <<< "$tag_jobs" | jq -e --arg mode coverage-tag -f check-release-jobs.jq >/dev/null; then exit 1; fi
    fi
    for edit in '.jobs[0].conclusion="skipped"' '.jobs[0].name="other"' 'del(.jobs[0])'; do
      if jq "$edit" <<< "$payload" | jq -e --arg mode "$workflow" -f check-release-jobs.jq >/dev/null; then exit 1; fi
    done
  done
  echo 'Release scan controls passed'
  exit 0
fi

COMMIT_SHA=${1:?expected the exact release commit}
tag=${2:?expected the release tag}
ci_run=
for workflow in dependency-audit.yml semgrep.yml ci.yml coverage.yml gitleaks.yml; do
  runs=$(gh api --method GET "repos/$GITHUB_REPOSITORY/actions/workflows/$workflow/runs" \
    -f head_sha="$COMMIT_SHA" -f event=push -F per_page=100)
  jq -e '.total_count == (.workflow_runs | length)' <<< "$runs" >/dev/null
  refs=(main)
  case "$workflow" in
    ci.yml|coverage.yml|gitleaks.yml) refs+=("$tag") ;;
  esac
  for ref in "${refs[@]}"; do
    absent=reject
    mode=$workflow
    if [[ $workflow == ci.yml ]]; then
      mode=ci
      if [[ $ref == main ]]; then absent=allow; fi
    elif [[ $workflow == coverage.yml && $ref == "$tag" ]]; then
      mode=coverage-tag
    fi
    run=$(select_run "$ref" "$absent" <<< "$runs") || {
      echo "Missing or unsuccessful $workflow push on $ref for $COMMIT_SHA" >&2
      exit 1
    }
    if [[ $run == absent ]]; then continue; fi
    gh api "repos/$GITHUB_REPOSITORY/actions/runs/$run/jobs?filter=latest&per_page=100" |
      jq -e --arg mode "$mode" -f check-release-jobs.jq >/dev/null
    if [[ $mode == ci && -z $ci_run ]]; then ci_run=$run; fi
  done
done
printf '%s\n' "$ci_run"
