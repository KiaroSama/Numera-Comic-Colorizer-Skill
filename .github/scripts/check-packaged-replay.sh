#!/usr/bin/env bash
set -euo pipefail

archive=$1
executable=$2
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
unzip -q "$archive" -d "$scratch/bundle"
cd "$scratch/bundle"

cli="./bin/$executable"
fixture=examples/character-correspondence
book="$scratch/replay"
for asset in docs/character-correspondence-acceptance.md docs/verification.md examples/character-references/materials.json; do
  test -s "$asset"
done
"$cli" import "$fixture/page.png" --out "$book" --json | jq -e '.pages | length == 1' >/dev/null
"$cli" masks build --project "$book" --json >/dev/null
cp "$fixture/sheet.png" "$book/work/references/sheet.png"
"$cli" references correspondence-prepare --project "$book" --sources "$fixture/sources.json" \
  --page p00001 --json > "$scratch/packet.json"
jq -e --slurpfile result "$fixture/result.json" \
  '.request_id == $result[0].request_id and .request_sha256 == $result[0].request_sha256' "$scratch/packet.json" >/dev/null
"$cli" references correspondence-import --project "$book" --proposal "$fixture/result.json" --json |
  jq -e '.unresolved_count == 1' >/dev/null
"$cli" palette lock --project "$book" --json | jq -e '.palette.characters | length == 3' >/dev/null
"$cli" masks hints --project "$book" --page p00001 --json | jq -e '.hints | length == 3' >/dev/null
"$cli" compose --project "$book" --mode region-flat --device cpu --json >/dev/null
test -s "$book/work/rendered/p00001.png"
