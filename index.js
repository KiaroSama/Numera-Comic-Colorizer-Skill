// @ts-check
// OpenCode loads index.js from the configured plugin directory.
import { readFileSync, realpathSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const skills = fileURLToPath(new URL("./skills", import.meta.url));
const name = "numera-comic-colorizer";
const names = [name, name + "-character-sheets", "persian", "persian-writing", "avoid-ai-writing", "ux-writing"];

/** @param {string} id */
function loadSkill(id) {
  const path = join(skills, id, "SKILL.md");
  if (realpathSync(path) !== path) throw new Error("Unexpected skill path for " + id);
  const source = readFileSync(path, "utf8").replaceAll("\r\n", "\n");
  const end = source.indexOf("\n---\n");
  const header = source.slice(0, end).split("\n");
  const content = source.slice(end + 5);
  const description = header.find(line => line.startsWith("description: "))?.slice(13).trim();
  if (end < 0 || header[0] !== "---" || header[1] !== "name: " + id || !description || !content.trim()) {
    throw new Error("Invalid skill file for " + id);
  }
  return { id, name: id, description, path, content };
}

/** @typedef {{ skills?: { paths?: string[] } }} Config */
/** @typedef {{ add: (entry: ReturnType<typeof loadSkill>) => void }} Draft */
/** @typedef {{ skill: { transform: (apply: (draft: Draft) => void) => unknown } }} Context */

export async function NumeraPlugin() {
  return {
    /** @param {Config} config */
    config(config) {
      config.skills ??= {};
      const paths = config.skills.paths ??= [];
      if (!paths.includes(skills)) paths.push(skills);
    },
  };
}

export default {
  id: name,
  server: NumeraPlugin,
  /** @param {Context} ctx */
  async setup(ctx) {
    const entries = names.map(loadSkill);
    await ctx.skill.transform(draft => {
      for (const entry of entries) draft.add(entry);
    });
  },
};
