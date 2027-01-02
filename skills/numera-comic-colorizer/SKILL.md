---
name: numera-comic-colorizer
description: Use when coloring manga, manhwa, manhua, or comics. Preserve ink, text, and screentones. Start from page art or resume work. Check requests, review color proposals, and verify PNG, CBZ, or PDF exports. Use approved colors and character sheets if provided. Includes four native editorial writing guides for authorized translation and review.
license: GPL-3.0-or-later
metadata:
  version: "1.6.1"
compatibility: Requires the portable numera-comic-colorizer binary on Windows or Linux (x64 or arm64). Local color proposals work offline. A compatible host image tool is optional.
---

# Numera Comic Colorizer

Use the supplied images and material references to check character colors, costume changes, and repairs across black-and-white pages. Colorize from the imported source. Keep each page's exact pixel dimensions (`width x height`). Do not resize or crop the page or distort its aspect ratio. Apply color only. Leave line art, textures, screentones, hatching, and object shapes untouched. Never redraw or restyle the art.

The Rust CLI owns local import, exchange validation, composition, and QA. A host image tool or artist can propose color; a proposal is never the final page. Do not overwrite input art or send it outside the workspace without authorization for the actual destination.

## Start or resume

Check that the host can find the signed `numera-comic-colorizer` CLI and the companion `numera-comic-colorizer-character-sheets` skill. Run `doctor` and open the [recovery guide](references/recovery.md) before resuming. If the host prefixes skill names, use its registered names. Load one copy of each skill. Read `metadata.version` from each loaded `SKILL.md` and compare both values with `numera-comic-colorizer --version`. A catalog can list a newer release than the one your host loaded. If they differ, update the pair and the CLI from the same signed release. Once the update finishes, reload the plugin and check the versions again before resuming a chapter.

Get the source, output location and format (page folder, CBZ, or raster PDF), and any user-locked colors or approved references. Use lossless delivery unless the user requests a JPEG quality level. Keep originals, working files, and exports separate. For an existing project, run `status` and `resume` first. Check `blocked_review_reasons` before resubmitting a page. If an older project already has a valid review for an unchanged color insert, run `qa verify-review` to restore its progress marker. Run sequentially unless parallel mode is authorized for this workflow; [parallel coordination](references/parallel-workflow.md) governs workers and merges.

PowerShell 7 example (replace the bundle, input, and project paths):

```powershell
$BundleRoot = "$env:LOCALAPPDATA\Numera Comic Colorizer Bundle"
$ColorizerExe = Join-Path $BundleRoot 'bin\numera-comic-colorizer.exe'
$ProjectBase = 'C:\Comics\Chapter 01 Color'
$ProjectFile = Join-Path $ProjectBase 'work\project.json'
& $ColorizerExe doctor
if ($LASTEXITCODE -ne 0) { throw 'Doctor failed.' }
& $ColorizerExe import 'C:\Comics\Chapter 01.cbz' --out $ProjectBase
if ($LASTEXITCODE -ne 0) { throw 'Import failed.' }
& $ColorizerExe status --project $ProjectFile --json
if ($LASTEXITCODE -ne 0) { throw 'Status failed.' }
```

Give `import --out` the project base directory. The CLI creates `work/` inside it. Use `--project $ProjectFile` for later steps. Use `--json` for machine output and read diagnostics separately.

Save the live evidence manifest beside the project folder and the export. Set `project_dir` and `package` relative to the manifest's directory. Use paths relative to `work/` for rendered pages. For example, if `manifest.json`, `Book/` and `Book.cbz` are in the same directory, use `"project_dir": "Book"`, `"package": "Book.cbz"` and `"path": "rendered/p00001.png"`. The evaluator rejects absolute paths and `..` components. Use forward slashes on every platform.

Use one still image per page and per host original. Supply JPEGs with separate component scans directly. For a PDF, keep the original file and check a known color on the imported page, including inline artwork. If an older import changed a known color, keep the existing workspace and reimport the original in a fresh one. Use UTF-8 for `ComicInfo.xml` and XML 1.0 if it has a declaration.

Use `import --reading-direction ltr` or `--reading-direction rtl` to override the direction. Otherwise import reads `ComicInfo.xml` from a CBZ, CBR, or folder, and `<Manga>YesAndRightToLeft</Manga>` selects right-to-left.

## Cast approval before coloring

You can import a chapter from the page art alone. For a new chapter with a cast-driven palette or an explicit cast review, use `numera-comic-colorizer-character-sheets` after import. Register each appearance, show the actual current sheets to the human, and wait for acceptance of the packet before palette lock or page coloring. When resuming a project with a cast roster, check the current decision with `cast status`. [Character sheet workflow](../numera-comic-colorizer-character-sheets/SKILL.md)

Bind each named region to the exact accepted character and state, including when the swatch uses manual RGB. Use the roster's `non_cast_props` entry with its own `character_id` and `state_id` for a named prop. A prop's character ID must be disjoint from the cast appearances. If the diagnostic names a missing appearance, amend the roster, register its sheet, and obtain acceptance for the current packet.

## Color a translated edition

For every explicitly authorized editorial translation or text-review handoff, before drafting **and** before reviewing the translated text, open all four native writing skills and their complete local guides: [persian](../persian/SKILL.md), [persian-writing](../persian-writing/SKILL.md), [avoid-ai-writing](../avoid-ai-writing/SKILL.md), and [ux-writing](../ux-writing/SKILL.md). Follow [the editorial handoff](references/editorial-handoff.md). Apply only rules relevant to the target language and text role. If any skill is missing, stop that editorial handoff and restore the complete bundle. A color-only request does not require the writing guides and never changes lettering.

Import each language from its own source. Preserve its page order, spreads, lettering, marks and any color inserts. Use the approved cast packet for that edition. When transferring a host-colored guide between scans, use `guide project` with that page’s source, editorial exclusions and panel geometry. Inspect an unlettered destination area where the donor has text. Ink, lettering and watermark samples must stay in the destination coordinates.

Use `masks guide-colors` to keep a small approved accent inside a larger region, such as a colored iris against surrounding skin. If an uncertain detector rectangle covers illustrated material, inspect it in the source and use the evidence-backed `masks revise` route. A mostly empty page can use a reviewed subject mask to distinguish exterior paper from actual artwork. Compare the native render and the decoded export with the physical source and approved references before delivery.

## Six stages, seven roles

| Stage | Role | Required handoff |
| --- | --- | --- |
| 1 | Reference & Character Color Planner | Evidence-ranked references, distinct character states, provisional or conflicted colors marked |
| 2 | Protection & Color Layout Planner | Source-coordinate region mapping and inspected protection, editable, uncertain, alpha, and region-ID masks |
| 3 | Reference, Palette & Style Review Agent | Review reference identity and lighting; approve and lock the palette, style, and scene decisions before color application |
| 4 | Color Application Agent | Route requests to verified host capabilities or local input, ingest validated candidates, and locally compose from the source |
| 5a | Adversarial Color & Preservation Reviewer | Open every full rendered page and required crop; record artifact-bound pass/fail receipts. Read-only on art, masks, and palettes |
| 5b | Targeted Color Defect Repair Agent | Change only failed regions and affected dependencies within the repair budget. Return changed artifacts to 5a; never approve own repair |
| 6 | Final Continuity & Delivery Agent | Verify current QA and review receipts, inspect continuity, and run `qa package` on the export. Never waive failures |

[Workflow and prompts](references/multi-agent-workflow.md) defines the handoffs. Record completed searches with `references ingest --record-search-round <CHARACTER[:STATE]> --search-round-id <ID>` and keep the receipts on resume. Use `qa repair` or `repair plan` to plan fixes; `qa check` records the round once it validates a new post-repair render. If no repair is needed, record that 5b had no input. Do not claim independent review if a single agent performed separate role passes.

For large pages, pass grayscale PNG planes to `masks revise` through the [mask override JSON](references/preservation.md) instead of embedding pixel arrays. When a host uses a known fixed-size preset, prepare the job with `jobs prepare --target-size <WIDTHxHEIGHT>`. See [host image tools](references/host-image-tools.md) for declaring a result transform and handling a size mismatch.

## Supplied character images

Open the supplied artwork and canonical manga pages. Reuse any current accepted cast packet and approved views. Build and inspect the masks, then use `references correspondence-prepare` to obtain native-size reference images, page overlays and exact editable regions. Use the active agent's vision to match character, appearance, part and reference crop. Keep ambiguous or occluded parts unresolved. When vision is unavailable, record automatic matching as pending and use explicit manual mappings if available. [Character reference workflow](references/reference-research.md#supplied-character-artwork)

Import the proposal with `references correspondence-import`. Inspect its mapping, overlays and staged patch colors before completing Stage 3 palette approval. After the first lock, approve each additional staged appearance with `palette revise --project BOOK --character ID --state STATE`. Use `masks hints` for approved interior controls and `compose --mode region-flat --device auto` for native base colors. For reference-guided smooth-field rendering, forward the verified canonical source and every required patch from the immutable job, retain the actual invocation receipt, and complete local composition and visual review. [Host image contract](references/host-image-tools.md#character-material-bindings)

## Delivery quality

For private PDF review, run `private-proof --project <book> --out draft.proof.pdf` after explicit cast approval. Use a fresh path outside the work directory. Every page is marked unfinished. A proof cannot satisfy package QA or replace a final export.

Use `export --quality lossless` (the default) for lossless PNG folders, CBZ, or Flate-compressed raster PDF. The optional pure Rust JPEG levels are `very-low` (50), `low` (68), `medium` (82), and `high` (92). They write `.jpg` pages in folders or CBZ, or `DCTDecode` raster streams in PDF. They affect only delivery files. Leave `work/originals/` and `work/rendered/` untouched. `preview` is a lossless PNG folder and has no `--quality` flag.

Export every page with one quality setting. Run `qa package` on the delivery. If it flags mixed encodings, regenerate the whole package from the approved revision. It verifies exact decoded pixels for lossless exports (`lossless_verified: true`) and checks decoded RGB fidelity for JPEG (`lossless_verified: false`). It checks chapter metadata in CBZ and page geometry in raster PDF, including the visible crop and image placement.

## What blocks publication

- A changed protected or uncertain pixel, or any change outside the editable mask. Preserve ink, text, sound effects, gutters, and screentone details as defined by the masks. Read [preservation](references/preservation.md) before editing masks or composing.
- A missing, stale, failed, or self-approved review receipt. Run `qa check --fail-on-defects` for the built-in policy, or `qa check --policy <policy.json> --fail-on-defects` for the selected custom policy. An explicit check without `--policy` selects the built-in policy. Repeat review when the policy changes, then run `qa verify-review`, `export` and `qa package`. Stop when a step fails. Mark any `preview` as unfinished and never present it as verified delivery.
- For a resampled proposal that disturbs screentones, use `compose --mode smooth-field --chroma-only --job <job-id>` to keep the approved material brightness. Check masks and run the same QA and independent review before export.
- If two verified proposals tie, compare them before choosing one with `compose --mode smooth-field --job <job-id>`. Keep both receipts. Choosing a job does not change its eligibility. If verification fails, use the job ID in the diagnostic when available. Before retrying, inspect the full job directory and check each request against the render job schema in the matching platform ZIP.
- When a page uses a host result, a missing original, unverified crop placement or unknown submission outcome blocks delivery. A waiting host request cannot supply that page. Consult its saved recovery reason before retrying. A separately composed local render can ship after it passes its own QA and review. See [host image tools](references/host-image-tools.md) and [recovery](references/recovery.md).

Read [reference research](references/reference-research.md) for source priority and search limits, [color policy](references/color-policy.md) for character states and scene light, [quality review](references/quality-review.md) before Stage 5, and [GPU policy](references/gpu-policy.md) when selecting or diagnosing a compute device.
