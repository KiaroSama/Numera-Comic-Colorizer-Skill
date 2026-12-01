# Reference research

Run `references discover --project <path>` to look for local colored pages and covers and prepare search briefs. The CLI does not search online. Use host search only within the authorized scope and do not upload private source pages or crops to a search tool without permission.

| Priority | Evidence |
| --- | --- |
| 0 | User-locked colors |
| 1 | Local colored pages for the same edition and character state |
| 2 | Official material, including relevant colored covers |
| 3 | Anime reference, labeled as adaptation evidence |
| 4 | Verified web reference |
| 5 | Provisional inference or an artist's proposal |

Compare edition, identity, costume, material, and lighting before sampling color. The priority order only applies to evidence that matches the target. Do not use another costume's color to fill an unknown. Preserve user locks and record disagreements between credible sources rather than averaging them away.

Use at most three search rounds per unresolved character. Start with the series, edition, aliases, and official material; refine with the exact costume or chapter; then try a verified alternate source if needed. Open the actual source page and inspect the image in context. A thumbnail alone does not establish canon. Stop once the question is answered or the cap is reached; leave the color provisional or ask for a user decision when the ambiguity affects application.

Stage approved files locally and ingest the manifest with `references ingest --project <path> --manifest <path>`. Ingest local cover crops and user-locked references without spending a search round. To record a completed external search, pass both `--record-search-round <CHARACTER[:STATE]>` and `--search-round-id <ID>`. Reuse that ID when submitting more evidence from the same search.

Record source type and priority, source page URL, sanitized image URL, retrieval time, attribution, edition, character/state IDs, region or crop, lighting, and status. The CLI computes SHA-256 from local bytes and deduplicates. Keep attribution with the evidence. A source image's availability does not grant permission to redistribute it.

## Supplied character artwork

Build masks, inspect each editable page, and pick the numeric region label for each character part. Character identification, costume selection, and correspondence are manual. Put the reference images beside a UTF-8 JSON manifest. For example, this assigns a coat cropped from two images to label 2 on one page. Substitute the actual page ID and label from `masks inspect`.

```json
{
  "schema_version": 1,
  "parts": [{
    "character_id": "mira",
    "state_id": "winter",
    "part": "coat",
    "images": [
      {"path": "front.png", "crop": [32, 16, 24, 32]},
      {"path": "back.png", "crop": [8, 24, 24, 24]}
    ],
    "targets": [{"page_id": "page-0001", "label": 2}]
  }]
}
```

```powershell
numera-comic-colorizer masks build --project .\Book
numera-comic-colorizer masks inspect --project .\Book --page page-0001
numera-comic-colorizer references character-import --project .\Book --manifest .\Art\materials.json
# Inspect work/references/palette-proposal.json and its material PNGs before approving.
numera-comic-colorizer palette lock --project .\Book
numera-comic-colorizer compose --project .\Book --mode region-flat --device auto
```

Images use portable paths relative to the manifest's directory. Absolute paths, parent traversal and symlinks are rejected. Supply an optional lowercase `sha256` on each image to pin the original file. The importer accepts still PNG, JPEG, WebP and TIFF through the page decoder. Coordinates are `[x, y, width, height]` in pixels **after EXIF orientation**. Omit `crop` to use the whole image. Embedded ICC profiles are not transformed. A manifest can contain 64 input patches and 256 targets in total. Each image is limited to 32 MiB and 16 Mi pixels, each patch to 2 Mi pixels, and staged PNGs to 64 MiB.

For each crop, pixels below 50% opacity are ignored. The base color is a channel-wise 10% trimmed linear-light mean. Each distinct patch contributes one equally weighted base color to the part; duplicate patches for the same part are rejected. When the Euclidean distance between any two patch colors exceeds 0.12 in OKLab, the import fails without changing the proposal or bank. Select a narrower crop or assign a separate costume or lighting state. Measurements assume sRGB and are not physical material estimates.

The material profile records the full image digest, crop, patch digest, accepted sample count and base sRGB. In 8-bit display units, `luma_range` and `chroma_range` are the 95th minus 5th percentile of weighted luma and RGB channel spread respectively. `mean_luma_step` is the mean absolute luma difference between adjacent opaque samples horizontally and vertically. The cropped PNG remains available with full reference detail, including alpha. Multiple characters may use the same source or patch with independent associations.

The import stages user-selected evidence and a provisional proposal. The explicit palette lock approves the colors and assignments, binds page, original geometry and mask identity, and records the approved colors in region evidence for native composition and QA. Existing manual swatches are preserved. For an existing imported part, set `"replace_existing": true` and give its full new list of images to propose changed evidence. Review and apply one changed character state per revision with `palette revise --project .\Book --character mira --state winter --file .\Book\work\references\palette-proposal.json`. Re-import explicit targets after mask changes and confirm the revised palette. All other required regions still need approved colors.

Native region-flat uses the approved base color and preserves source tone. For a capable external smooth-field host, prepare jobs with `jobs prepare --project .\Book --mode smooth-field --capabilities .\host-capabilities.json`. Each request identifies the relevant local PNGs, their SHA-256 hashes and a per-region material profile. A host can use the patches and measured chroma variation to choose smooth color modulation. The host must preserve source geometry, linework, shading and screentones. No learned recognition, native texture synthesis, automatic remote upload or host inference is included. The existing compositor and review gates remain authoritative.

Each host mapping includes its numeric label, source-space bounding box, a pixel inside the region, and a work-relative 16-bit label PNG with its SHA-256. The adapter verifies this file, selects pixels equal to the label, and registers the region mask with the same source transform. When multiple character bindings name the same physical patch path and digest, attach that PNG once and retain all association IDs. A request or prompt exceeding 16 MiB must be split by reducing targets or patches.

When mask edits change the region labels, include every affected character part in the new manifest and set `"replace_targets": true` for each part whose old target list must be replaced. Review the staged proposal, then run `palette rebind-materials --project .\Book`. This command changes only scoped material assignments and allows several states to be confirmed together. The replacement releases a prior matching assignment only when its page and exact labelled pixel membership still match. Reusing a numeric label for different pixels preserves a new manual assignment. Rebinding invalidates affected renders. Unrelated manual assignments remain intact.

Before using a material-guided host candidate, smooth-field composition checks the registered proposal for changes to protected samples, unsupported chromatic contours, damaged ink, structural edge mismatches and screentone-energy drift. A failed check leaves the earlier rendered artifacts intact. These numerical checks complement visual review.
