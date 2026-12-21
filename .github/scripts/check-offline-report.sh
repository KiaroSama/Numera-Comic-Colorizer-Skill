#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."

validate() {
    jq -se --arg mode "$1" --slurpfile manifest tests/fixtures/manifest.json \
        -f .github/scripts/check-acceptance.jq >/dev/null
}

sanitize() {
    jq -se --arg mode sanitize --slurpfile manifest tests/fixtures/manifest.json \
        -f .github/scripts/check-acceptance.jq
}

if [[ ${1:-} == --self-test ]]; then
    report=$(jq -n --slurpfile fixture tests/fixtures/manifest.json '
      {network:"isolated_linux",live:null,physical_gpu:false,
       parity:{adapter_name:"Synthetic CPU",backend:"Cpu",device_type:"Cpu",driver:"",kind:"CpuOnly",fallback_reason:null,runs:["cpu","cpu"]},
       cases:($fixture[0].cases | map(. + {status:(if .id=="A22" then "pending_live_host" elif .id=="A27" then "pending_hardware" else "pass" end),evidence:"Fixture evidence"}))} |
       .cases[26].evidence = "Rgba8 on cpu, Rgba16 on cpu, Synthetic CPU (Cpu), backend Cpu," |
       .cases[27].evidence = "Project journal; import before and after publication; merge refused and repeated publication; update before and after commit marker; Export refused before approval and preserved already promoted output" |
       .cases[35].evidence = "Hosted Linux execution was isolated from networking." |
       .counts = (reduce .cases[] as $case ({}; .[$case.status] += 1))')
    validate gate <<< "$report"
    validate publish <<< "$report"
    failed=$(jq '.cases[0].status = "fail" | .counts = (reduce .cases[] as $case ({}; .[$case.status] += 1))' <<< "$report")
    failed=$(jq '.cases[0].evidence = "raw error /tmp/fixture-user/private.pdf diagnostic_token=private"' <<< "$failed")
    if validate publish <<< "$failed"; then
        echo 'Raw failure diagnostics accepted' >&2
        exit 1
    fi
    failed=$(sanitize <<< "$failed")
    validate publish <<< "$failed"
    jq -e '.cases[0].evidence == "Offline check A01 did not pass." and
      (tostring | contains("private") | not)' <<< "$failed" >/dev/null
    if validate gate <<< "$failed"; then
        echo 'Failing offline report passed its gate' >&2
        exit 1
    fi
    for change in '.live={"secret":"not for publication"}' '.extra="unexpected"' '.counts.fail=1' 'del(.cases[0].evidence)' '.cases[0].extra="unexpected"'; do
        if jq "$change" <<< "$report" | validate publish; then
            echo "Invalid offline report accepted: $change" >&2
            exit 1
        fi
    done
    if validate publish <<< '{not-json}'; then
        echo 'Malformed offline report accepted' >&2
        exit 1
    fi
    echo 'Offline acceptance publication fixtures passed.'
elif [[ $# == 1 ]]; then
    [[ -f $1 && $(wc -c < "$1") -le 1048576 ]]
    safe=$(sanitize < "$1")
    validate publish <<< "$safe"
    printf '%s\n' "$safe"
else
    echo 'Usage: check-offline-report.sh --self-test | <report.json>' >&2
    exit 1
fi
