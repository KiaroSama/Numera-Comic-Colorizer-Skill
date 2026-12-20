#!/usr/bin/env bash
# Exercise the documented offline workflow using only files from the portable ZIP.
set -Eeuo pipefail

log() {
    local level=$1
    shift
    case "$level" in
        INFO|WARNING|ERROR|DEBUG) ;;
        *) level=ERROR; set -- "Invalid logging level." ;;
    esac
    printf '%s [%s] %s\n' "$(date -u +'%Y-%m-%dT%H:%M:%SZ')" "$level" "$*" >&2
}

trap 'status=$?; log ERROR "Portable archive check failed at line $LINENO (exit $status)."; exit "$status"' ERR
archive_dir=$(cd "$(dirname "$1")" && pwd)
archive_name=$(basename "$1")
binary=$2
log INFO "Verifying the portable archive checksum."
(cd "$archive_dir" && sha256sum --check "$archive_name.sha256")
scratch=$(mktemp -d)
trap 'if ! rm -rf -- "$scratch"; then log WARNING "Could not remove the temporary replay directory."; fi' EXIT
cd "$scratch"
mkdir portable
if [[ "$binary" == *.exe ]]; then
    PORTABLE_ZIP=$(cygpath -w "$archive_dir/$archive_name") pwsh -NoProfile -NonInteractive \
        -Command '$ErrorActionPreference = "Stop"; Expand-Archive -LiteralPath $env:PORTABLE_ZIP -DestinationPath portable'
else
    unzip -q "$archive_dir/$archive_name" -d portable
fi
cli="./portable/bin/$binary"
log INFO "Replaying folder, CBZ and CBR metadata recovery and delivery with the extracted CLI."
(
    NUMERA_PORTABLE_TEST_CLI="$PWD/portable/bin/$binary"
    if [[ "$binary" == *.exe ]]; then
        NUMERA_PORTABLE_TEST_CLI=$(cygpath -w "$NUMERA_PORTABLE_TEST_CLI")
    fi
    export NUMERA_PORTABLE_TEST_CLI
    cd "$GITHUB_WORKSPACE"
    cargo test --workspace --all-features --locked --target "$MATRIX_TARGET" \
        --test portable_metadata --color never -- --nocapture
) 2>&1 | tee metadata-replay.log
grep -Fq 'Using the extracted portable executable for all chapter operations.' metadata-replay.log
grep -Fq 'test result: ok. 1 passed' metadata-replay.log
log INFO "The portable CLI rejected invalid sidecars and an altered delivery. Corrected files passed."
fixture=./portable/examples/character-correspondence
log INFO "Installing and removing both skills through every host format."
for host in agent-plugins agent-bundle claude-code codex cursor antigravity copilot devin hermes kimi kiro muse gemini qwen pi opencode opencode-config skills-only; do
    dest="hosts/$host"
    mkdir -p "$dest/skills/other"
    printf 'untouched' > "$dest/skills/other/SKILL.md"
    "$cli" --json install --source portable --target "$dest" --format "$host" --preview | jq -e '(.write|length) > 2 and .remove == []' >/dev/null
    test "$(find "$dest" -type f | wc -l)" -eq 1
    "$cli" --json install --source portable --target "$dest" --format "$host" >/dev/null
    "$cli" --json update --source portable --target "$dest" --format "$host" >/dev/null
    while IFS= read -r asset || [[ -n "$asset" ]]; do
        asset=${asset%$'\r'}
        case "$asset" in
            skills/*) cmp "portable/$asset" "$dest/$asset" ;;
        esac
    done < portable/install/skill-files.txt
    case "$host" in
        agent-bundle) cmp portable/plugin.json "$dest/plugin.json"; test ! -e "$dest/commands" ;;
        cursor)
            cmp portable/.cursor-plugin/plugin.json "$dest/.cursor-plugin/plugin.json"
            cmp portable/.cursor-plugin/marketplace.json "$dest/.cursor-plugin/marketplace.json"
            ;;
        antigravity) test ! -e "$dest/plugin.json"; cmp portable/.antigravity-plugin/plugin.json "$dest/.antigravity-plugin/plugin.json" ;;
        kiro) cmp portable/dev.kiro/INSTRUCTIONS.md "$dest/dev.kiro/INSTRUCTIONS.md" ;;
        muse)
            cmp portable/.muse-plugin/plugin.json "$dest/.muse-plugin/plugin.json"
            cmp portable/.muse-plugin/marketplace.json "$dest/.claude-plugin/marketplace.json"
            test ! -e "$dest/.muse-plugin/marketplace.json"
            test ! -e "$dest/.claude-plugin/plugin.json"
            ;;
        qwen) cmp portable/qwen-extension.json "$dest/qwen-extension.json" ;;
        hermes) cmp portable/.hermes-plugin/__init__.py "$dest/__init__.py" ;;
        copilot)
            cmp portable/.copilot-plugin/plugin.json "$dest/plugin.json"
            for command in colorize qa references repair resume; do
                asset="com.github.copilot/commands/$command.md"
                cmp "portable/$asset" "$dest/$asset"
            done
            ;;
        opencode) cmp portable/.opencode/v1.js "$dest/.opencode/v1.js" ;;
        opencode-config) cmp portable/.opencode/opencode.json "$dest/.opencode/opencode.json"; test ! -e "$dest/index.js" ;;
        skills-only) test ! -e "$dest/commands" ;;
    esac
    [[ "$host" == copilot ]] || test ! -e "$dest/com.github.copilot"
    "$cli" --json uninstall --target "$dest" >/dev/null
    test "$(cat "$dest/skills/other/SKILL.md")" = untouched
    test "$(find "$dest" -type f | wc -l)" -eq 1
done
log DEBUG "Checking standalone skills in a workspace with an unrelated skill."
mkdir -p "Project café/.agents/skills/other"
printf 'untouched' > "Project café/.agents/skills/other/SKILL.md"
"$cli" --json install --source portable --project "Project café" --client codex >/dev/null
diff -r portable/skills/numera-comic-colorizer "Project café/.agents/skills/numera-comic-colorizer"
diff -r portable/skills/numera-comic-colorizer-character-sheets "Project café/.agents/skills/numera-comic-colorizer-character-sheets"
"$cli" --json update --source portable --skills-dir "Project café/.agents/skills" --preview | jq -e '.write == [] and .remove == []' >/dev/null
"$cli" --json uninstall --client codex --project "Project café" >/dev/null
test "$(cat "Project café/.agents/skills/other/SKILL.md")" = untouched
test "$(find "Project café" -type f | wc -l)" -eq 1
log INFO "Replaying the shipped host result in a clean copy of the bundled workspace."
cp -R ./portable/examples/host-exchange HostExchange
"$cli" --json jobs ingest --project HostExchange --result HostExchange/outcome_unknown.json | jq -e '.kind == "state_updated"' >/dev/null
"$cli" --json jobs ingest --project HostExchange --result HostExchange/result.json | jq -e '.kind == "candidate_ready"' >/dev/null
test -s HostExchange/work/logs/run.jsonl
log DEBUG "Running legacy import and cast status with the extracted CLI."
"$cli" --json import ./portable/examples/host-exchange/work/originals/page.png --out Legacy | jq -e '(.pages | length) == 1' >/dev/null
"$cli" --json cast status --project Legacy/work | jq -e '.status == "legacy" and .packet_sha256 == null' >/dev/null
log INFO "Checking metadata rejection and retry in the same workspace."
mkdir Chapter
cp "$fixture/page.png" Chapter/001.png
printf '%s' '<?xml version="1.0" encoding="UTF-16"?><ComicInfo><Title>Chapter</Title></ComicInfo>' > Chapter/ComicInfo.xml
if "$cli" --json import Chapter --out Retry > rejected.json 2> rejected.log; then
    log ERROR "The CLI accepted a declaration that disagrees with the bytes."
    exit 1
fi
test ! -e Retry/work/project.json
grep -q 'ComicInfo.xml' rejected.json rejected.log
printf '%s' '<?xml version="1.0" encoding="UTF-8"?><ComicInfo><Title>第１話 &amp; ★</Title><Manga>YesAndRightToLeft</Manga></ComicInfo>' > Chapter/ComicInfo.xml
"$cli" --json import Chapter --out Retry | jq -e '.source_spec.chapter_metadata.title == "第１話 & ★" and .reading_direction == "right-to-left"' >/dev/null
log INFO "Replaying the bundled character correspondence example."
"$cli" --json import "$fixture/page.png" --out Book | jq -e '(.pages | length) == 1' >/dev/null
"$cli" masks build --project Book
cp "$fixture/sheet.png" Book/work/references/sheet.png
"$cli" --json references correspondence-prepare --project Book --sources "$fixture/sources.json" --page p00001 > packet.json
jq -e --slurpfile expected "$fixture/result.json" \
    '.request_id == $expected[0].request_id and .request_sha256 == $expected[0].request_sha256' packet.json >/dev/null
request_path=$(jq -er '.request_path' packet.json)
jq -e --slurpfile expected "$fixture/request.json" '. == $expected[0]' "Book/work/${request_path%$'\r'}" >/dev/null
"$cli" --json references correspondence-import --project Book --proposal "$fixture/result.json" | jq -e '.unresolved_count == 1' >/dev/null
"$cli" --json palette lock --project Book | jq -e '.palette.characters | length == 3' >/dev/null
"$cli" --json masks hints --project Book --page p00001 | jq -e '.hints | length == 3' >/dev/null
"$cli" --json compose --project Book --mode region-flat --device auto | jq -e 'length == 1 and .[0].protected_changed_pixels == 0' >/dev/null
"$cli" --json qa check --fail-on-defects --project Book | jq -e 'length == 1 and .[0].passed == true' >/dev/null
log INFO "Portable correspondence replay and page QA passed."
