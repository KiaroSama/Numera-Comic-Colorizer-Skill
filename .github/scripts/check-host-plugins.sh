#!/usr/bin/env bash
# Exercise registration without starting a session or invoking an image provider.
set -euo pipefail

python3 -IB - <<'PY'
import json
import runpy
import shutil
import tempfile
from pathlib import Path

names = ("numera-comic-colorizer", "numera-comic-colorizer-character-sheets")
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
    for folder in (Path(".hermes-plugin"), root):
        assert json.loads((folder / "plugin.yaml").read_text(encoding="utf-8"))["name"] == names[0]
        register = runpy.run_path(str(folder / "__init__.py"))["register"]
        registry = Registry()
        register(registry)
        assert set(registry.seen) == set(names)
    (root / "skills" / names[1] / "SKILL.md").unlink()
    empty = Registry()
    try:
        register(empty)
    except FileNotFoundError:
        assert not empty.seen
    else:
        raise AssertionError("Hermes accepted an incomplete skill pair")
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
assert.deepEqual(seen.map(s => s.id), [pkg.name, pkg.name + "-character-sheets"]);
for (const record of seen) {
  assert.equal(record.id, record.name);
  assert.equal(record.path, resolve("skills", record.name, "SKILL.md"));
  const source = readFileSync(record.path, "utf8");
  assert(source.includes("description: " + record.description + "\n"));
  assert(record.content.trim().length > 0 && source.endsWith(record.content));
}
JS
