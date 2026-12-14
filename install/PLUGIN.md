# Numera Comic Colorizer

This plugin contains two skills. Start with `numera-comic-colorizer-character-sheets` to prepare and approve the cast. Use `numera-comic-colorizer` for chapter import, color, review, repair, and export.

1. Download the matching signed [Windows or Linux package](https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill/releases/latest). Verify the signature, extract it and make the executable in `bin/` available to your host. Run `numera-comic-colorizer doctor`.
2. Choose one [installation route for your host](https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill/blob/main/docs/plugin-installation.md). For an Antigravity import, extract the dedicated Antigravity archive and run `agy plugin install .` in the folder containing its `plugin.json`.
3. Start a fresh session and confirm that both skills and their references are available. Keep artwork in a separate project. The plugin does not connect to an image service on startup.

The plugin archives contain no CLI binary. Check `PROVENANCE.txt` for the version and source commit of a signed release. The code and skills use the GNU General Public License, version 3 or later.
