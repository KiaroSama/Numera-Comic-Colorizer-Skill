# Numera Comic Colorizer

This plugin contains six skills: two colorization skills and four writing guides. Start with `numera-comic-colorizer-character-sheets` to prepare and approve the cast. Use `numera-comic-colorizer` for chapter import, color, review, repair, and export.

1. Download the matching signed [Windows or Linux package](https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill/releases/latest). Verify the signature, extract it and make the executable in `bin/` available to your host. Run `numera-comic-colorizer doctor`.
2. Choose one [installation route for your host](https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill/blob/main/docs/plugin-installation.md). For an Antigravity import, extract the dedicated Antigravity archive and run `agy plugin install .` in the folder containing its `plugin.json`.
3. Start a fresh session and confirm that all six skills and their references are available. Keep artwork in a separate project. The plugin does not connect to an image service on startup.

The plugin archives contain no CLI binary. Check `PROVENANCE.txt` for the version and source commit of a signed release. The native code and colorization skills use GNU GPL-3.0-or-later. The four writing guides retain their upstream MIT licenses and notices.

The four bundled writing skills are `persian`, `persian-writing`, `avoid-ai-writing` and `ux-writing`. Load every one and its complete local guide at each authorized editorial translation or review handoff; color-only work keeps existing lettering unchanged. Their licenses/notices and upstream versions are separate from the two native colorization skills' CLI version.
