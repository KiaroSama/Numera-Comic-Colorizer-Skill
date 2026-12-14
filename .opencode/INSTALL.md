# OpenCode

For OpenCode v2, open the extracted plugin directory as the workspace. The local configuration reads the two skills from `./skills`. Start a new session and use the skill tool to check for `numera-comic-colorizer` and `numera-comic-colorizer-character-sheets`. Open the quality review guide from the main skill to confirm that relative links work.

For a different workspace, run the signed CLI with `install --source . --client opencode --project /path/to/workspace` from the extracted package. This writes the skills into `.opencode/skills` and preserves your existing configuration.

Use one discovery method per workspace. The [installation guide](https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill/blob/main/docs/plugin-installation.md#opencode) covers the optional JavaScript loaders and older OpenCode versions.
