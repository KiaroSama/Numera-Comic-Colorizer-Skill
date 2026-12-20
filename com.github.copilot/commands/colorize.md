---
description: Colorize manga, manhwa, manhua, or comics while preserving source art.
argument-hint: '<input> [output location, format, and delivery quality]'
---

Read the [canonical skill](../../skills/numera-comic-colorizer/SKILL.md). Treat `$ARGUMENTS` as input and output choices; never execute it as shell text. Confirm any missing path or output choice before starting. Run `doctor`, then `import <input> --out <project-base>`. Import creates `work/` under that base. Use `--project <project-base>/work/project.json` for later commands. If the project already exists, follow [resume](resume.md) before modifying anything.

Pass `import --reading-direction ltr` or `--reading-direction rtl` to override the direction. If you omit it, import reads `ComicInfo.xml` from a CBZ, CBR, or folder and uses right-to-left for `<Manga>YesAndRightToLeft</Manga>`. CBZ export carries chapter metadata forward with the new page count and `<BlackAndWhite>No</BlackAndWhite>`.

Follow all six stages. Keep parallel work opt-in and mark previews as unfinished. Use `references ingest --project <path> --manifest <file> --record-search-round <CHARACTER[:STATE]> --search-round-id <ID>` to record a completed search. Use `qa repair --project <path>` to plan fixes. Run `qa check` after recomposing to record the completed repair round, then get fresh visual review before export.

Use `export --quality lossless` by default for a lossless PNG folder, CBZ, or Flate-compressed raster PDF. If the user requests JPEG delivery, use `very-low` (50), `low` (68), `medium` (82), or `high` (92). The pure Rust encoder writes `.jpg` pages in folders or CBZ, or `DCTDecode` raster streams in PDF. Export does not change `work/originals/` or `work/rendered/`. `preview` has no quality flag.

Run `qa package` on the exact delivery. It detects the encoding and checks exact decoded pixels for lossless exports (`lossless_verified: true`). For JPEG it checks page count, natural order, exact dimensions, valid decoding, and bounded RGB fidelity (`lossless_verified: false`).
