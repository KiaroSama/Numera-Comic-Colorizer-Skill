#!/usr/bin/env bash
# Validate and install the exact directory from the checkout or the verified portable ZIP.
set -Eeuo pipefail
log() {
    printf '%s [%s] %s\n' "$(date -u +'%Y-%m-%dT%H:%M:%SZ')" "$1" "$2" >&2
}
trap 'status=$?; log ERROR "Claude marketplace check failed at line $LINENO (exit $status)."; exit "$status"' ERR
unset GH_TOKEN GITHUB_TOKEN
export DISABLE_AUTOUPDATER=1 CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1
cd "${1:?Provide an extracted package or a source checkout}"
marketplace=$PWD
version=$(jq -er '.version' .claude-plugin/plugin.json)
log INFO "Checking Claude plugin $version and its marketplace in a temporary profile."
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
export HOME="$work"
archive=claude-code-linux-x64-2.1.347.tgz
curl -fsSL --retry 3 "https://registry.npmjs.org/@anthropic-ai/claude-code-linux-x64/-/$archive" -o "$work/$archive"
expected=d77652855330a16b626d8bd3fa0977c040d38b0905a35b1562d5d158d2a2ae0c6482dc5adbdf0ad32711d8bdb4d2acb7486429698babe3e0fb57616a00a7e649
printf '%s  %s\n' "$expected" "$work/$archive" | sha512sum --check --strict
tar -xzf "$work/$archive" -C "$work" --strip-components=1 package/claude
chmod +x "$work/claude"
"$work/claude" plugin validate .
"$work/claude" plugin validate .claude-plugin/marketplace.json
export CLAUDE_CONFIG_DIR="$work/profile"
export NO_COLOR=1 COLUMNS=180
mkdir -p "$CLAUDE_CONFIG_DIR" "$work/client"
cd "$work/client"
"$work/claude" plugin marketplace add "$marketplace"
name=numera-comic-colorizer
id="$name@numera-comic-colorizer-skill"
"$work/claude" plugin install "$id"
"$work/claude" plugin list > "$work/installed.txt"
grep -F -- "$id" "$work/installed.txt"
grep -iw enabled "$work/installed.txt"
"$work/claude" plugin details "$name" > "$work/details.txt"
grep -E '(^|[^[:alnum:]_-])numera-comic-colorizer([^[:alnum:]_-]|$)' "$work/details.txt"
grep -F numera-comic-colorizer-character-sheets "$work/details.txt"
"$work/claude" plugin uninstall "$id"
log INFO "Claude loaded both skills and removed the test installation."
