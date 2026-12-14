# Pi

Pass the extracted plugin directory to `pi install /absolute/path/to/plugin`. The private package declares its skills under `pi.skills` and has no install scripts. This directory only contains setup instructions.

For a single project, use the signed CLI with `install --source . --client pi --project /path/to/workspace` instead. Open a new session, check that Pi lists both `numera-comic-colorizer` and `numera-comic-colorizer-character-sheets`, and confirm that the main skill can open its reference guides.
