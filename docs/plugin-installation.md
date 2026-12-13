# Install both skills

Use one installation method per host. The main skill runs the chapter workflow. The character-sheets skill prepares references for approval. Both use the same [signed CLI](https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill/releases/latest). Verify the archive, extract it and make its `bin` directory available to your host. The plugin never downloads a runtime or submits artwork on startup.

## GitHub Copilot CLI

```sh
copilot plugin marketplace add KiaroSama/Numera-Comic-Colorizer-Skill
copilot plugin install numera-comic-colorizer@numera-comic-colorizer-skill
copilot plugin list
```

The repository includes a Copilot manifest and a compatible marketplace index. For a direct install, `--format copilot` places the Copilot manifest at the installed root as `plugin.json`. Check that directory with `copilot --plugin-dir /absolute/path/to/numera-copilot plugin list`. Look for the enabled plugin and two installed skills. For a local copy, point `copilot plugin marketplace add` at the extracted archive directory. VS Code users can also use the skills directory below.

## Hermes Agent

For the native plugin, run these commands from an extracted Linux archive. Set the target under your own Hermes profile if you use a different home directory.

```sh
target="$HOME/.hermes/plugins/numera-comic-colorizer"
./bin/numera-comic-colorizer install --source . --target "$target" --format hermes
hermes plugins enable numera-comic-colorizer
```

Restart the session. The installer puts `plugin.yaml` and `__init__.py` next to `skills/`. The entry point checks both skill files before registering either one. It runs no session hooks. To use the portable Agent Plugins adapter instead, follow the [repository install](../README.md#install). Disable the plugin before removing the installation.

## Codex

Run these commands from the extracted archive or the repository root. The catalog points to the public Git repository, so installation needs network access.

```sh
codex plugin marketplace add .
codex plugin list --marketplace numera-comic-colorizer-skill --available --json
codex plugin add numera-comic-colorizer@numera-comic-colorizer-skill
codex plugin list --marketplace numera-comic-colorizer-skill --json
```

Check that the plugin is installed and enabled. Start a new session and look for both skills. The portable `--format codex` target is a plugin directory for an existing catalog, so use the extracted archive or repository root for `marketplace add`. For an offline installation, use the [skills directory](#clients-that-read-skillmd) instead.

## Native loaders

Run the commands from the extracted archive or a clean checkout when a command uses `./`. Host marketplaces and permissions vary. Inspect the source and approve only the plugin you chose.

| Host | Installation |
| --- | --- |
| Claude Code | Use [the Claude marketplace commands](../README.md#install). |
| Codex app | Add this repository as a marketplace. Its `.agents/plugins/marketplace.json` lists `numera-comic-colorizer`. |
| Cursor | Open the plugin directory containing `.cursor-plugin/plugin.json` in the local plugin workflow. |
| Antigravity | `agy plugin install https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill` |
| Devin CLI | `devin plugins install KiaroSama/Numera-Comic-Colorizer-Skill` |
| Factory Droid | `droid plugin marketplace add https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill` then `droid plugin install numera-comic-colorizer@numera-comic-colorizer-skill` |
| Gemini CLI | `gemini extensions install https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill` |
| Grok Build | Use the local plugin directory with the root `plugin.json` or add the Claude-compatible marketplace in clients supporting it. |
| Kimi Code | Load the directory containing `.kimi-plugin/plugin.json` or use the skills directory below. |
| Muse | `muse plugins install ./` then `muse plugins approve numera-comic-colorizer` |
| Pi | `pi install git:github.com/KiaroSama/Numera-Comic-Colorizer-Skill`. Pi reads `pi.skills` in `package.json`. |
| Qwen Code | `qwen extensions install KiaroSama/Numera-Comic-Colorizer-Skill` then select `numera-comic-colorizer`. |

### OpenCode

Merge one entry into your existing `opencode.json`. For V1, point directly at the callable entry point. Older loaders invoke every export, so they need this file.

```json
{
  "plugin": ["file:///absolute/path/to/numera-comic-colorizer/.opencode/v1.js"]
}
```

For V2 (2.0.4 or later), use the directory containing `index.js`.

```json
{
  "plugins": ["/absolute/path/to/numera-comic-colorizer"]
}
```

V1 adds the skills folder once and preserves existing search paths. V2 registers the two skill records with their descriptions, paths and content. Neither adapter adds instructions to unrelated sessions.

## Portable installer

The signed CLI can prepare a directory for any loader. For example, from the extracted archive on Linux, run the following commands at install time, on the next upgrade, and when removing the plugin. On Windows use `.\bin\numera-comic-colorizer.exe` and an absolute target path in your profile.

```sh
target="$HOME/.local/share/numera-copilot"
./bin/numera-comic-colorizer install --source . --target "$target" --format copilot
# On upgrade
# ./bin/numera-comic-colorizer update --source . --target "$target" --format copilot
# To remove
# ./bin/numera-comic-colorizer uninstall --target "$target"
```

Choose `agent-plugins`, `claude-code`, `codex`, `cursor`, `antigravity`, `copilot`, `devin`, `hermes`, `kimi`, `muse`, `gemini`, `pi` or `opencode`. Point your host at the resulting directory. The CLI tracks owned files in the target and refuses to overwrite unrelated files. Use a separate target for `portable-binary`. Keep the source and destination separate.

Choose a target that supports hard links, such as NTFS on Windows. Install and update check link support before moving any existing files. The installer retains a staged link until it commits or rolls back. If interrupted recovery reports a changed file, move the conflicting file to a separate location and retry with the same target. Leave the transaction directory and backups in place.

Older installers moved staged files into place. A legacy update can restore a matching backup when the destination has the recorded new digest and the stage is absent. An interrupted first install lacks that backup, so if no link remains, preserve the file separately before retrying.

### Clients that read SKILL.md

Use `--format skills-only` with one of these targets. The installer creates the two folders under `skills/` and copies their references. It adds no plugin loader or slash command. If a host already reads a shared skills directory, install the pair only once.

| Client | Target directory |
| --- | --- |
| Codex, Devin, Gemini CLI, OpenCode, Pi | `$HOME/.agents` |
| VS Code with Copilot | `$HOME/.copilot` |
| Antigravity | `$HOME/.gemini/antigravity` |
| Cline | `$HOME/.cline` |
| Hermes | `$HOME/.hermes` |
| Kimi CLI | `$HOME/.kimi-code` |
| Kiro CLI and IDE | `$HOME/.kiro` |
| Mistral Vibe | `$HOME/.vibe` |
| Nanobot | `$HOME/.nanobot/workspace` |
| OpenClaw | `$HOME/.openclaw` |
| Trae | `$HOME/.trae` |

```sh
./bin/numera-comic-colorizer install --source . --target "$HOME/.copilot" --format skills-only
```

Reload the host. Check that it lists `numera-comic-colorizer` and `numera-comic-colorizer-character-sheets`. Run `numera-comic-colorizer doctor --json` in the same environment to check the CLI and device. Skill discovery alone cannot verify a live image tool or a physical GPU.
