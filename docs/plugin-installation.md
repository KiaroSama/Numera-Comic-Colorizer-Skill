# Install the native and editorial skills

Use one installation method per host. The main skill runs the chapter workflow. The character-sheets skill prepares references for approval. Both use the same [signed CLI](https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill/releases/latest). Verify the archive, extract it and make its `bin` directory available to your host. The plugin never downloads a runtime or submits artwork on startup. For an offline version check, compare `metadata.version` in both `SKILL.md` files with `numera-comic-colorizer --version`. All three should match.

## Pick a package

| Signed ZIP suffix | What to do after extraction |
| --- | --- |
| `windows-x64`, `windows-arm64`, `linux-x64`, `linux-arm64` | Run the CLI from `bin/`. The same package contains the full plugin source. |
| `plugin-portable` | Use the directory with `plugin.json` for native import or as `--source` with the matching platform CLI. Keep hidden directories when copying the package. |
| `plugin-antigravity` | Run `agy plugin install .` at its root. This archive contains the dedicated manifest, all six skills, their guides, the license, a readme and provenance. It has no other loaders. |

The CLI never picks a user profile for you. To put just the six skills in a specific project, skip to [standalone skills](#clients-that-read-skillmd). To avoid duplicate discovery, use a single route for each workspace. Different hosts may share the same directory.

## GitHub Copilot CLI

```sh
copilot plugin marketplace add KiaroSama/Numera-Comic-Colorizer-Skill
copilot plugin install numera-comic-colorizer@numera-comic-colorizer-skill
copilot plugin list
```

The repository includes a Copilot manifest and a compatible marketplace index. For a direct install, `--format copilot` places the Copilot manifest at the installed root as `plugin.json`. Check that directory with `copilot --plugin-dir /absolute/path/to/numera-copilot plugin list`. Look for the enabled plugin and six installed skills. For a local copy, point `copilot plugin marketplace add` at the extracted archive directory. VS Code users can also use the skills directory below.

Find `colorize.md`, `qa.md`, `references.md`, `repair.md`, and `resume.md` under `com.github.copilot/commands/` in both the portable archives and the installed Copilot layout. In a Copilot session, ask it to read the prompt file and supply the paths or options requested there.

## Hermes Agent

For the native plugin, run these commands from an extracted Linux archive. Set the target under your own Hermes profile if you use a different home directory.

```sh
target="$HOME/.hermes/plugins/numera-comic-colorizer"
./bin/numera-comic-colorizer install --source . --target "$target" --format hermes
hermes plugins enable numera-comic-colorizer
```

Restart the session. The installer puts `plugin.yaml` and `__init__.py` next to `skills/`. The entry point checks all six skill files before registering any one. It runs no session hooks. To use the portable Agent Plugins adapter instead, follow the [repository install](../README.md#install). Disable the plugin before removing the installation.

## Codex

Run these commands from the extracted archive or the repository root. The catalog points to the public Git repository, so installation needs network access.

```sh
codex plugin marketplace add .
codex plugin list --marketplace numera-comic-colorizer-skill --available --json
codex plugin add numera-comic-colorizer@numera-comic-colorizer-skill
codex plugin list --marketplace numera-comic-colorizer-skill --json
```

Check that the plugin is installed and enabled. Start a new session and look for all six skills. The portable `--format codex` target is a plugin directory for an existing catalog, so use the extracted archive or repository root for `marketplace add`. For an offline installation, use the [skills directory](#clients-that-read-skillmd) instead.

## Native loaders

Run the commands from the extracted archive or a clean checkout when a command uses `./`. Host marketplaces and permissions vary. Inspect the source and approve only the plugin you chose.

| Host | Installation |
| --- | --- |
| Claude Code | Use [the Claude marketplace commands](../README.md#install). |
| Codex app | Add this repository as a marketplace. Its `.agents/plugins/marketplace.json` lists `numera-comic-colorizer`. |
| Cursor | Import `.cursor-plugin/marketplace.json` or open the directory containing `.cursor-plugin/plugin.json`. Check `version` in the plugin manifest. The [catalog schema](https://github.com/cursor/plugins/blob/main/schemas/marketplace.schema.json) allows the release number in `metadata.version`. |
| Antigravity | Use the dedicated ZIP above. The `antigravity` installer format retains the hidden manifest for clients that read it. |
| Devin CLI | Sign in first, including for a local install. Run `devin plugins install KiaroSama/Numera-Comic-Colorizer-Skill`. |
| Factory Droid | Run `droid plugin marketplace add https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill` and `droid plugin marketplace list`. Use the value in the `MARKETPLACE` column in `droid plugin install numera-comic-colorizer@<marketplace> --scope user`. A local directory can have a different display name. |
| Gemini CLI | `gemini extensions install https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill` |
| Grok Build | Use the local plugin directory with the root `plugin.json` or add the Claude-compatible marketplace in clients supporting it. |
| Kiro | Run `kiro-cli powers install /absolute/path/to/plugin` with CLI v3 or import the portable directory as an [Agent Plugins Power](https://kiro.dev/docs/powers/create/). Kiro reads `plugin.json` and `dev.kiro/INSTRUCTIONS.md`. For a skills-only setup use `--client kiro --project <path>`. |
| OpenClaw | Install the reviewed local bundle with `openclaw plugins install /absolute/path/to/plugin`. Inspect the requested permissions before confirming. Check `openclaw plugins inspect numera-comic-colorizer` and `openclaw skills list`. For workspace-only skills, use `--client openclaw`. |
| Kimi Code | Load the directory containing `.kimi-plugin/plugin.json` or use the skills directory below. |
| Muse | Run `muse plugins validate ./` and `muse plugins install ./` for direct installation. For a local marketplace, follow the steps below. |
| Pi | Run `pi install /absolute/path/to/plugin` on the portable directory. Pi reads `pi.skills` in the private `package.json`. |
| Qwen Code | Run `qwen extensions install https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill` and check `qwen extensions list`. Qwen can load the full bundle as Agent Plugins. To use `qwen-extension.json` alone, run `qwen extensions link /absolute/path/to/qwen-target` on a `--format qwen` installation. |

### Cline, Mistral Vibe and Nanobot

Choose **one** of these commands for your host. Run it from the extracted platform package. Each installs the same `plugin.json` and all six skills. Add `--preview --json` first to inspect the file list. To upgrade later, replace `install` with `update` and keep the target path.

```sh
cli=./bin/numera-comic-colorizer
"$cli" install --source . --format cline --target "$HOME/.agents/plugins/numera-comic-colorizer"
"$cli" install --source . --format mistral-vibe --target "${VIBE_HOME:-$HOME/.vibe}/plugins/numera-comic-colorizer"
"$cli" install --source . --format nanobot --target "$HOME/.nanobot/workspace/plugins/numera-comic-colorizer"
```

- **Cline** discovers the directory on hosts with Agent Plugins support. Start a new session. The separate `cline plugin install` command expects a JavaScript entry point. For a project that reads only skills, use `--client cline --project .` from the project with `--source` set to the extracted package.
- **Mistral Vibe** lists each skill under the `numera-comic-colorizer:` namespace. The suggested prompt asks to see the cast sheets. You decide when to send it.
- **Nanobot** reads the `plugins` folder of its active workspace. Adjust the example if you use a custom workspace. Review and enable the local package in the web interface. Check all six bundled skills again after updating. A change to the package can require fresh approval.

If your client lacks plugin discovery, use its [standalone skills directory](#clients-that-read-skillmd).

### Muse Code

For a local marketplace, use the CLI from the platform archive to prepare a dedicated directory. Muse reads the native `.muse-plugin/plugin.json` and discovers the local catalog at `.claude-plugin/marketplace.json`. The full bundle also has a Codex catalog for Git installs, which Muse reads first if you register the entire bundle.

```sh
target="$HOME/.local/share/numera-muse"
./bin/numera-comic-colorizer install --source . --target "$target" --format muse
muse plugins marketplace add numera-comic-colorizer-skill "$target"
muse plugins install numera-comic-colorizer@numera-comic-colorizer-skill
```

For either route, inspect the plugin with `muse plugins inspect numera-comic-colorizer --json`. After reviewing its six bundled skills, run `muse plugins approve numera-comic-colorizer` and inspect again. All six skills should appear under `effective_capabilities` in the JSON output. For a marketplace upgrade, run the installer with `update` and the same target. Then run `muse plugins marketplace update numera-comic-colorizer-skill` and `muse plugins update numera-comic-colorizer`. If another plugin owns the destination catalog, choose a fresh directory.

### OpenCode

OpenCode V2 can discover the skills directly when you open the portable root as a workspace. The bundled `.opencode/opencode.json` points at `./skills`. The `opencode-config` format prepares an isolated directory with this configuration and the skills. For an existing project with its own settings, use `--client opencode --project <path>` to avoid editing those settings.

To use a JavaScript loader instead, merge one entry into your existing `opencode.json`. For V1, point directly at the callable entry point. Older loaders invoke every export, so they need this file.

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

V1 adds the skills folder once and preserves existing search paths. V2 registers the six skill records with their descriptions, paths and content. Neither adapter adds instructions to unrelated sessions.

## Portable installer

The signed CLI can prepare a directory for any loader. For example, from the extracted archive on Linux, run the following commands at install time, on the next upgrade, and when removing the plugin. On Windows use `.\bin\numera-comic-colorizer.exe` and an absolute target path in your profile.

```sh
target="$HOME/.local/share/numera-copilot"
./bin/numera-comic-colorizer install --source . --target "$target" --format copilot --preview --json
./bin/numera-comic-colorizer install --source . --target "$target" --format copilot
# On upgrade
# ./bin/numera-comic-colorizer update --source . --target "$target" --format copilot
# To remove
# ./bin/numera-comic-colorizer uninstall --target "$target"
```

Use a separate target outside the source for each plugin. For current bundles, the CLI checks the native skills and any editorial bundle, required entry points and linked documents before it replaces any files. An older versionless Claude layout can be compatible with the historical single loader. Its install receipt alone does not establish that all six bundled skills are available. In Claude, verify the loaded `numera-comic-colorizer`, `numera-comic-colorizer-character-sheets`, `persian`, `persian-writing`, `avoid-ai-writing`, and `ux-writing` entries and upgrade using the current signed bundle and the same target if any is missing.

| `--format` | Installed layout |
| --- | --- |
| `agent-plugins` | Portable manifest, catalog, commands and skills |
| `agent-bundle` | Root manifest and skills. `cline`, `grok-build`, `mistral-vibe`, `nanobot` and `openclaw` select this layout. |
| `claude-code` | Claude manifest, catalog, commands and skills. `factory-droid` selects this layout. |
| `codex`, `cursor`, `antigravity` | Host descriptor, commands and skills. Cursor also gets its catalog. |
| `copilot`, `hermes` | Host entry files next to `skills/` |
| `devin`, `kimi`, `muse` | Native descriptors and skills. The Muse target adds the local catalog under `.claude-plugin/`. |
| `kiro` | Portable manifest, Power instructions and skills |
| `gemini`, `qwen` | Extension manifest and skills. `qwen-code` selects `qwen`. |
| `pi`, `opencode` | Package and entry point. OpenCode also gets the V1 adapter. |
| `opencode-config` | V2 workspace settings and skills |
| `skills-only` | All six skill folders under `<target>/skills/` |

Use `portable-binary` only with a platform source and its own target. It installs the CLI under `bin/`.
On Unix, the source must have the owner execute bit set. A byte-identical installed binary must also be owner-executable; restore that permission before updating. The installer never changes permissions on an existing file to repair its mode.

On Windows, the installer creates its lock under `%LOCALAPPDATA%\numera-comic-colorizer\locks`. A packaged app can redirect that directory on first use. The installer rechecks the resolved directory and file identity before making changes. Run one installer at a time for a given target across different profiles or packaged and unpackaged shells. Their lock directories can differ.

Add `--preview --json` to install, update or uninstall to see relative paths in `write` and `remove`. Preview refuses a pending transaction and leaves it alone. A regular operation checks the target again and handles recovery under its lock. Back up edits before using `--overwrite-modified`. Unowned files at a required path block installation.

Uninstall requires the ownership manifest. It skips owned files that are already absent, so the preview and receipt list only files that would actually be removed. Modified, unreadable or substituted paths block removal. A file missing at planning time that reappears before commit also blocks removal.

Installer failures retain the `VALIDATION` code in JSON and may include an `installer_reason`. Automation can distinguish `busy`, `changed`, `conflict`, `unsupported_links`, `rollback`, and `cleanup`; validation failures, unsafe paths, missing assets and lower-level errors have their own reason values. A rollback failure requires preserving the recovery files and reviewing the message before retrying.

Choose a target that supports hard links, such as NTFS on Windows. Installs and updates that stage new files need hard link support. A Windows removal-only transaction may proceed without link creation. On other platforms, removal also needs hard link support for backups. The installer retains a staged link until it commits or rolls back. If recovery stops, close the host and back up the installation, including hidden files, before retrying. Keep the transaction directory, backups and journal intact. Check the marker in `.numera-comic-colorizer-transaction/`.

- **Pending rollback**. When only `pending.json` exists, a separate file can block rollback. Editing a newly published file in place also changes its staged hard link. In either case, copy the affected file outside the installation and verify your edits. Move the installed file to a separate safe location outside the installation. Leave the transaction directory and its contents alone. Retry the same command with the same target. The `update` command rolls back the interrupted changes and then applies the requested update in one run. After it succeeds, compare your saved copy with the updated file before reapplying edits. If the command removes that path, keep your copy outside the installation.
- **Committed update**. If `committed.json` exists, cleanup must preserve the published version. Copy your edits outside the installation. Check the affected entry's `after` digest against the original signed package. If the target and its staged name still refer to the same file, restore the verified bytes in place, keeping the hard link intact. A replacement by rename breaks that link. If the stage is already gone, restore the target to the recorded digest before retrying. If you cannot confirm the digest or the link was broken, keep the old installation and its journal untouched and install into a fresh directory. Reapply your saved edits only after verification.

Older installers moved staged files into place. A legacy update can restore a matching backup when the destination has the recorded new digest and the stage is absent. An interrupted first install lacks that backup, so if no link remains, preserve the file separately before retrying.

### Clients that read SKILL.md

Use `--project` and `--client` together, or give the exact discovery directory with `--skills-dir`. These commands copy the six skill folders and their references directly into that directory. They omit commands and loaders. Keep using the same destination for updates and removal. If you previously used `--format skills-only`, keep using its original `--target` so the ownership record stays in the right place.

```sh
cli=./bin/numera-comic-colorizer
project=/path/to/chapter-workspace
"$cli" install --source . --project "$project" --client codex --preview
"$cli" install --source . --project "$project" --client codex
# From the next extracted release
# "$cli" update --source . --project "$project" --client codex
# "$cli" uninstall --project "$project" --client codex
```

| `--client` | Directory relative to `--project` |
| --- | --- |
| `claude` | `.claude/skills` |
| `codex`, `antigravity`, `pi`, `gemini` | `.agents/skills` |
| `cursor` | `.cursor/skills` |
| `kiro` | `.kiro/skills` |
| `cline` | `.cline/skills` |
| `hermes` | `.hermes/skills` |
| `opencode` | `.opencode/skills` |
| `copilot`, `vscode` | `.github/skills` |
| `openclaw` | `skills` |
| `qwen` | `.qwen/skills` |
| `grok-build` | `.grok/skills` |

For clients with a user-selected directory, check the active profile first. These are common locations.

| Client | Example `--skills-dir` |
| --- | --- |
| Devin | `$HOME/.agents/skills` |
| Kimi Code | `$HOME/.kimi-code/skills` |
| Mistral Vibe | `$HOME/.vibe/skills` |
| Nanobot | `$HOME/.nanobot/workspace/skills` |
| Trae | `$HOME/.trae/skills` |
| VS Code with Copilot | `$HOME/.copilot/skills` |

```sh
./bin/numera-comic-colorizer install --source . --skills-dir "$HOME/.vibe/skills"
```

Reload the host. Check that it lists `numera-comic-colorizer` and `numera-comic-colorizer-character-sheets`. Run `numera-comic-colorizer doctor --json` in the same environment to check the CLI and device. Skill discovery alone cannot verify a live image tool or a physical GPU.

## Bundled writing guides

The four bundled writing skills are `persian`, `persian-writing`, `avoid-ai-writing` and `ux-writing`. Load every one and its complete local guide at each authorized editorial translation or review handoff; color-only work keeps existing lettering unchanged. Their licenses/notices and upstream versions are separate from the two native colorization skills' CLI version. The published older two-skill packages and their installation receipts remain usable for color-only work; the new complete bundle is required for writing handoffs.
