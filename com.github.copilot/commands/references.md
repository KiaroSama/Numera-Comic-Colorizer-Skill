---
description: Find and stage evidence for character and costume colors.
argument-hint: '[path to project.json, default work/project.json]'
---

Read the [canonical skill](../../skills/numera-comic-colorizer/SKILL.md) and [reference policy](../../skills/numera-comic-colorizer/references/reference-research.md). Use `$ARGUMENTS` as the project path, or use `work/project.json` when omitted. Run `references discover` locally. If search is authorized and local evidence is insufficient, open actual source pages within the three-round cap per unresolved character. Ingest staged files with a manifest, then report which swatches are supported, conflicted, or still provisional.

For supplied artwork, open the actual reference images and pages and check current cast approval and masks. Run `references correspondence-prepare --project <path> --sources <catalog.json> --page <page-id>`. Use agent vision on the packet and source images to propose bindings or record uncertainty. Import with `references correspondence-import --project <path> --proposal <result.json>`. Review the mapping, overlays, staged patches and palette. If vision is unavailable, record the limitation and use existing explicit assignments with `references character-import --project <path> --manifest <materials.json>`. [Packet, batching and palette instructions](../../skills/numera-comic-colorizer/references/reference-research.md#supplied-character-artwork)
