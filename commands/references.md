---
description: Find and stage evidence for character and costume colors.
argument-hint: '[path to project.json, default work/project.json]'
---

Read the [canonical skill](../skills/numera-comic-colorizer/SKILL.md) and [reference policy](../skills/numera-comic-colorizer/references/reference-research.md). Use `$ARGUMENTS` as the project path, or use `work/project.json` when omitted. Run `references discover` locally. If search is authorized and local evidence is insufficient, open actual source pages within the three-round cap per unresolved character. Ingest staged files with a manifest, then report which swatches are supported, conflicted, or still provisional.

For supplied character artwork, build masks and inspect the page's numeric region labels. Run `references character-import --project <path> --manifest <materials.json>` to propose part colors and texture guidance. Review the patches, proposed swatches, and page bindings before `palette lock`. The [character reference workflow](../skills/numera-comic-colorizer/references/reference-research.md#supplied-character-artwork) describes the manifest, native color application, and host exchange.
