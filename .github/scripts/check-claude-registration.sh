#!/usr/bin/env bash
set -euo pipefail

name=numera-comic-colorizer
id="$name@numera-comic-colorizer-skill"

check() {
    local installed=$1 details=$2 version=$3
    jq -se --arg id "$id" --arg version "$version" '
      length == 1 and (.[0] | type == "array" and
      ([.[] | select(.id == $id)] | length == 1 and
        .[0].enabled == true and .[0].version == $version))
    ' <<< "$installed" >/dev/null || return 1
    jq -Rse --arg id "$id" --arg name "$name" '
      split("\n") | map(sub("\r$"; "")) |
      ([.[] | select(test("^\\s*Source:"))] | length == 1 and
        (.[0] | sub("^\\s*Source:\\s*"; "")) == $id) and
      ([.[] | select(test("^\\s*Skills \\([0-9]+\\)"))] |
        length == 1 and (.[0] |
          capture("^\\s*Skills \\((?<count>[0-9]+)\\)\\s+(?<names>[^\\r\\n]+)$") |
          (.count | tonumber) as $count |
          (.names | split(",") | map(gsub("^\\s+|\\s+$"; ""))) as $skills |
          ($skills | length) == $count and ($skills | unique | length) == $count and
          ($skills | index($name)) != null and
          ($skills | index("numera-comic-colorizer-character-sheets")) != null and
          (["persian", "persian-writing", "avoid-ai-writing", "ux-writing"] | all(. as $required | ($skills | index($required)) != null))))
    ' <<< "$details" >/dev/null
}

if [[ ${1:-} == --self-test ]]; then
    version=1.5.1
    installed='[{"id":"numera-comic-colorizer@numera-comic-colorizer-skill","enabled":true,"version":"1.5.1"}]'
    details=$'Numera Comic Colorizer (numera-comic-colorizer) 1.5.1\n  Source: numera-comic-colorizer@numera-comic-colorizer-skill\n  Skills (11)  colorize, numera-comic-colorizer, numera-comic-colorizer-character-sheets, persian, persian-writing, avoid-ai-writing, ux-writing, qa, references, repair, resume'
    check "$installed" "$details" "$version"
    reject() {
        if check "$1" "$2" "$version"; then
            echo 'Claude registration accepted invalid fixture' >&2
            exit 1
        fi
    }
    reject "$installed" "${details/Skills (11)  colorize, numera-comic-colorizer, numera-comic-colorizer-character-sheets, persian, persian-writing, avoid-ai-writing, ux-writing, qa, references, repair, resume/Skills (1)  numera-comic-colorizer-character-sheets}"
    reject "$installed" "${details/Skills (11)/Skills (10)}"
    reject "$installed" "${details/persian-writing/unauthorized-placeholder}"
    reject "$(jq -c '.[0].enabled = false | . + [{"id":"another","enabled":true}]' <<< "$installed")" "$details"
    reject "$(jq -c '. + .' <<< "$installed")" "$details"
    reject "$installed" "${details/qa, references/qa, qa}"
    reject "$installed" 'unrecognized output'
    reject 'unrecognized output' "$details"
    echo 'Claude registration fixtures passed.'
elif [[ $# == 3 ]]; then
    check "$(cat "$1")" "$(cat "$2")" "$3"
else
    echo 'Usage: check-claude-registration.sh --self-test | <list.json> <details.txt> <version>' >&2
    exit 1
fi
