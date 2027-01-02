#!/usr/bin/env bash
# Validate and install the exact directory from the checkout or the verified portable ZIP.
set -Eeuo pipefail
log() {
    printf '%s [%s] %s\n' "$(date -u +'%Y-%m-%dT%H:%M:%SZ')" "$1" "$2" >&2
}
trap 'status=$?; log ERROR "Claude marketplace check failed at line $LINENO (exit $status)."; exit "$status"' ERR
unset GH_TOKEN GITHUB_TOKEN
export DISABLE_AUTOUPDATER=1 CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1
registration="$(cd "$(dirname "$0")" && pwd)/check-claude-registration.sh"
bash "$registration" --self-test
cd "${1:?Provide an extracted package or a source checkout}"
marketplace=$PWD
version=$(jq -er '.version' .claude-plugin/plugin.json)
log INFO "Checking Claude plugin $version and its marketplace in a temporary profile."
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
export HOME="$work"
archive=claude-code-linux-x64-2.1.355.tgz
curl -fsSL --retry 3 "https://registry.npmjs.org/@anthropic-ai/claude-code-linux-x64/-/$archive" -o "$work/$archive"
expected=092ad78a603d990af70309687201ead99d25220131db7212aa5e37e115f2adb54255285c839516289734c218caf6be6baeab274c78cd57c9543c63a6eaefad8d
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
"$work/claude" plugin list --json > "$work/installed.json"
"$work/claude" plugin details "$name" > "$work/details.txt"
bash "$registration" "$work/installed.json" "$work/details.txt" "$version"
"$work/claude" plugin uninstall "$id"
log INFO "Claude loaded all six skills and removed the test installation."
