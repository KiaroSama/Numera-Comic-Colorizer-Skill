#!/usr/bin/env bash
# Exercise registration without starting a session or invoking an image provider.
set -euo pipefail

log() {
    printf '%s [%s] %s\n' "$(date -u +'%Y-%m-%dT%H:%M:%SZ')" "$1" "$2" >&2
}
trap 'status=$?; log ERROR "Plugin checks failed at line $LINENO (exit $status)."; exit "$status"' ERR
log INFO "Checking the local host descriptors and six skill paths."
version=$(jq -er '.version' plugin.json)
description=$(jq -er '.description' plugin.json)
grep -Fxq -- "description: $description" skills/numera-comic-colorizer/SKILL.md
for name in numera-comic-colorizer numera-comic-colorizer-character-sheets; do
    grep -Fxq "  version: \"$version\"" "skills/$name/SKILL.md"
done
for file in plugin.json .*-plugin/plugin.json gemini-extension.json qwen-extension.json package.json; do
    jq -e --slurpfile base plugin.json '
        [.name,.version,.license,.description] == ($base[0] | [.name,.version,.license,.description])
    ' "$file" >/dev/null
done
jq -e --arg version "$version" --slurpfile host .cursor-plugin/plugin.json \
    -f "$(dirname "$0")/check-cursor.jq" .cursor-plugin/marketplace.json >/dev/null
for file in .claude-plugin/marketplace.json .muse-plugin/marketplace.json; do
    jq -e --slurpfile base plugin.json '
        (.plugins | length) == 1 and .plugins[0].source == "./" and
        (.plugins[0] | [.name,.version,.description]) == ($base[0] | [.name,.version,.description])
    ' "$file" >/dev/null
done
jq -e 'has("category") == false and .["$schema"] == "https://antigravity.google/schemas/v1/plugin.json"' .antigravity-plugin/plugin.json >/dev/null
jq -e '. == {"$schema":"https://opencode.ai/config.json","skills":["./skills"]}' .opencode/opencode.json >/dev/null
for command in colorize qa references repair resume; do
    file="com.github.copilot/commands/$command.md"
    grep -Fxq -- "$file" install/skill-files.txt
    diff -u <(sed 's|\.\./skills/|../../skills/|g' "commands/$command.md") "$file"
done
for file in .hermes-plugin/INSTALL.md .pi/extensions/INSTALL.md .opencode/INSTALL.md dev.kiro/INSTRUCTIONS.md; do
    grep -Fq '`numera-comic-colorizer`' "$file"
    grep -Fq '`numera-comic-colorizer-character-sheets`' "$file"
    for name in persian persian-writing avoid-ai-writing ux-writing; do
        grep -Fq "\`$name\`" "$file"
        grep -Fxq "skills/$name/SKILL.md" install/skill-files.txt
    done
done
log DEBUG "Exercising Hermes registration and the OpenCode entry points."

python3 -IB - <<'PY'
import json
import runpy
import shutil
import tempfile
from pathlib import Path

names = ("numera-comic-colorizer", "numera-comic-colorizer-character-sheets", "persian", "persian-writing", "avoid-ai-writing", "ux-writing")
class Registry:
    def __init__(self):
        self.seen = {}

    def register_skill(self, name, path, *, description):
        assert name in names and name not in self.seen
        assert isinstance(path, Path) and path.name == "SKILL.md"
        assert path.parent.name == name
        text = path.read_text(encoding="utf-8")
        assert description and f"description: {description}\n" in text
        self.seen[name] = path

with tempfile.TemporaryDirectory() as temporary:
    root = Path(temporary) / "host café"
    shutil.copytree(".hermes-plugin", root)
    shutil.copytree("skills", root / "skills")
    base = json.loads(Path("plugin.json").read_text(encoding="utf-8"))
    for folder in (Path(".hermes-plugin"), root):
        manifest = {}
        for raw in (folder / "plugin.yaml").read_text(encoding="utf-8").splitlines():
            line = raw.strip()
            if not line or line.startswith("#"):
                continue
            key, sep, val = line.partition(": ")
            assert sep and key and key not in manifest, f"Invalid YAML line: {raw!r}"
            manifest[key] = json.loads(val.strip())
        assert [manifest.get(k) for k in ("name", "version", "license", "description")] == [base[k] for k in ("name", "version", "license", "description")]
        register = runpy.run_path(str(folder / "__init__.py"))["register"]
        registry = Registry()
        register(registry)
        assert set(registry.seen) == set(names)
    for name in names:
        path = root / "skills" / name / "SKILL.md"
        original = path.read_bytes()
        path.unlink()
        empty = Registry()
        try:
            register(empty)
        except FileNotFoundError:
            assert not empty.seen
        else:
            raise AssertionError("Hermes accepted an incomplete skill bundle")
        finally:
            path.write_bytes(original)
PY

node --input-type=module <<'JS'
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import plugin, { NumeraPlugin } from "./index.js";
import * as legacy from "./.opencode/v1.js";

const pkg = JSON.parse(readFileSync("package.json", "utf8"));
const market = JSON.parse(readFileSync(".agents/plugins/marketplace.json", "utf8"));
const codex = JSON.parse(readFileSync(".codex-plugin/plugin.json", "utf8"));
assert.equal(market.name, "numera-comic-colorizer-skill");
assert.deepEqual(market.plugins.map(entry => entry.name), [codex.name]);
assert.equal(codex.name, pkg.name);
const bundle = JSON.parse(readFileSync("plugin.json", "utf8"));
const { displayName, defaultPrompt, category, brandColor } = codex.interface;
assert.equal(market.plugins[0].description, bundle.description);
assert.equal(bundle.extensions["com.openai"].skills, codex.skills);
assert.deepEqual(bundle.extensions["ai.mistral.vibe"], {
  schemaVersion: 1,
  displayName,
  starterPrompt: { prompt: { en: defaultPrompt[1] }, submit: false }
});
assert.deepEqual(bundle.extensions["dev.nanobot"], {
  displayName, category, accentColor: brandColor
});
const { installation, authentication } = market.plugins[0].policy;
assert.equal(installation, "AVAILABLE");
assert.ok(["ON_INSTALL", "ON_USE"].includes(authentication), "Unsupported Codex authentication policy");

assert.equal(pkg.main, "./index.js");
assert.deepEqual(pkg.pi.skills, ["./skills"]);
assert.equal(plugin.id, pkg.name);
assert.equal(plugin.server, NumeraPlugin);
// Older OpenCode versions call every distinct export as a plugin function.
const loaders = [...new Set(Object.values(legacy))];
assert.deepEqual(loaders, [NumeraPlugin]);
const v1 = await loaders[0]({});
const config = { skills: { paths: ["/other"] } };
await v1.config(config);
await v1.config(config);
assert.deepEqual(config.skills.paths, ["/other", resolve("skills")]);
const seen = [];
await plugin.setup({ skill: { transform: apply => apply({ add: entry => seen.push(entry) }) } });
assert.deepEqual(seen.map(s => s.id), [pkg.name, pkg.name + "-character-sheets", "persian", "persian-writing", "avoid-ai-writing", "ux-writing"]);
for (const record of seen) {
  assert.equal(record.id, record.name);
  assert.equal(record.path, resolve("skills", record.name, "SKILL.md"));
  const source = readFileSync(record.path, "utf8");
  assert(source.includes("description: " + record.description + "\n"));
  assert(record.content.trim().length > 0 && source.endsWith(record.content));
}
JS
log INFO "Plugin checks passed."
