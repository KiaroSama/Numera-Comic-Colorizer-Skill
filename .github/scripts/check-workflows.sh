#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."

# Audit findings suppressed by zizmor's regular persona at the reviewed baseline.
# Concurrency: dependency-review has independent read-only PR checks.
# Pages: publishing the measured badge requires Pages and OIDC permissions.
# Release: actions reads the verified runs; signing creates artifacts and attestations;
# publication needs contents write and OIDC; verification reads the attestations.
# Semgrep: SARIF publishing uses the workflow's security-events permission.
baseline() {
    cat <<'EOF'
concurrency-limits	dependency-review.yml	jobs/review/name
concurrency-limits	dependency-review.yml	on
excessive-permissions	semgrep.yml	permissions/security-events
undocumented-permissions	coverage.yml	jobs/badge/permissions/id-token
undocumented-permissions	coverage.yml	jobs/badge/permissions/pages
undocumented-permissions	release.yml	jobs/resolve/permissions/actions
undocumented-permissions	release.yml	jobs/sign_and_publish/permissions/actions
undocumented-permissions	release.yml	jobs/sign_and_publish/permissions/attestations
undocumented-permissions	release.yml	jobs/sign_and_publish/permissions/contents
undocumented-permissions	release.yml	jobs/sign_and_publish/permissions/id-token
undocumented-permissions	release.yml	jobs/sign_windows/permissions/actions
undocumented-permissions	release.yml	jobs/verify_publication/permissions/attestations
undocumented-permissions	semgrep.yml	permissions/security-events
EOF
}

check_suppressions() {
    if grep -Ein 'zizmor[[:space:]]*:[[:space:]]*ignore' "$@"; then
        echo 'Workflow suppression needs explicit review.' >&2
        return 1
    fi
}

check_auditor() {
    jq -er '.[] as $r | $r.locations[] |
      [$r.ident, (.symbolic.key.Local.verbatim_path | gsub("\\\\";"/") | split("/")[-1]),
      ([.symbolic.route.route[] | (.Key // (.Index | tostring))] | join("/"))] | @tsv' "$1" |
        tr -d '\r' | LC_ALL=C sort | diff -u <(baseline | LC_ALL=C sort) -
}

shopt -s nullglob
workflows=(.github/workflows/*.yml .github/workflows/*.yaml)
(( ${#workflows[@]} > 0 ))
for config in .github/zizmor.yml .github/zizmor.yaml .zizmor.yml .zizmor.yaml zizmor.yml zizmor.yaml; do
    [[ ! -e $config ]] || { echo "New zizmor policy requires review: $config" >&2; exit 1; }
done
check_suppressions "${workflows[@]}"
actionlint -no-color -shellcheck= -pyflakes= "${workflows[@]}"
zizmor --offline --no-config --no-progress --format plain .github/workflows

scratch=$(mktemp -d "${RUNNER_TEMP:-.}/workflow-check.XXXXXX")
trap 'rm -f -- "$scratch/auditor.json" "$scratch/bad.yml" "$scratch/suppressed.yml" "$scratch/new-finding.json"; rmdir -- "$scratch"' EXIT
zizmor --offline --no-config --no-progress --no-exit-codes --persona auditor --format json .github/workflows > "$scratch/auditor.json"
check_auditor "$scratch/auditor.json"

if [[ ${1:-} == --self-test ]]; then
    printf 'name: broken\non: push\njobs: false\n' > "$scratch/bad.yml"
    if actionlint -no-color -shellcheck= -pyflakes= "$scratch/bad.yml"; then
        echo 'Invalid workflow passed actionlint.' >&2
        exit 1
    fi
    printf '# zizmor: ignore[template-injection]\n' > "$scratch/suppressed.yml"
    if check_suppressions "$scratch/suppressed.yml"; then
        echo 'New workflow suppression passed.' >&2
        exit 1
    fi
    jq '. + [.[0]]' "$scratch/auditor.json" > "$scratch/new-finding.json"
    if check_auditor "$scratch/new-finding.json"; then
        echo 'New auditor finding passed.' >&2
        exit 1
    fi
elif [[ $# != 0 ]]; then
    echo 'Usage: check-workflows.sh [--self-test]' >&2
    exit 1
fi
echo 'Workflow syntax and reviewed audit baseline verified.'
