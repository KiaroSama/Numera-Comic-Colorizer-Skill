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

Use at most three search rounds per unresolved character and state. An omitted state means `default`. Start with the series, edition, aliases, and official material. Refine with the exact costume or chapter, then try a verified alternate source if needed. Open the actual source page and inspect the image in context. A thumbnail alone does not establish canon. Stop once the question is answered or the cap is reached, leaving the color provisional or asking for a user decision when the ambiguity affects application.

Stage approved files locally and ingest the manifest with `references ingest --project <path> --manifest <path>`. Ingest local cover crops and user-locked references without spending a search round. To record a completed external search, pass both `--record-search-round <CHARACTER[:STATE]>` and `--search-round-id <ID>`. Each ID is owned by one target project-wide. For example, three authorized searches for `mira:winter` may use `winter-1`, `winter-2` and `winter-3`. Additional evidence from the first search can reuse `winter-1`, but a fourth distinct search exceeds the cap. A new search for `mira:summer` must use a fresh ID such as `summer-1`.

Record source type and priority, source page URL, sanitized image URL, retrieval time, attribution, edition, character/state IDs, region or crop, lighting, and status. The CLI computes SHA-256 from local bytes and deduplicates. Keep attribution with the evidence. A source image's availability does not grant permission to redistribute it. An externally sourced record (official material, anime reference or verified web) may remain in the bank for research, but it cannot authorize a palette swatch unless the exact character and appearance IDs and a nonblank series/edition are recorded. Record a source page or attributable offline publication for official/adaptation evidence, and both source and sanitized image URLs for web evidence. Inspect the original and distinguish official adaptation colors from the source edition; metadata alone does not authenticate identity or rights. If provenance or identity is missing, stage a corrected record with a new scoped ID or leave the swatch unresolved. User-locked and local-page evidence retain their existing scope rules.

## Supplied character artwork

Open the supplied originals and each target page. Identify the edition, character and appearance named for each reference. Use the existing cast workflow for an active roster, including its current human-accepted packet, registered sheets and approved views. Ask for a decision if the available evidence cannot distinguish two identities or outfits. An image-generation tool provides structured vision only when its actual capabilities support that operation.

1. Stage the authorized originals under the project's `work/` directory. Write a version 1 catalog with a `sources` array. Give each entry a unique `reference_id`, `character_id`, `state_id`, portable work-relative `path`, and lowercase SHA-256 of the actual file. Optional `parts` describe known parts and crops. The agent can select crops and labels from whole images; the owner can supply just the artwork and its known identity.
2. Build and inspect current masks. Run `references correspondence-prepare --project .\Book --sources .\Art\sources.json --page p00001 --json`, repeating `--page` for additional pages. Read `request_path`, `request_id` and the digest of the exact request bytes, `request_sha256`. The CLI returns `proposal_generated: false` because visual matching runs in the host agent.
3. Open each page's `canonical.path` and 16-bit `labels.path` relative to `work/`. Open the overlay, optional `regions[].detail.asset`, and each reference's full-size EXIF-oriented `oriented` PNG relative to the request directory. Inspect the exact native pixels for small accents and similar costumes. A detail's `page_rect` locates it on the full page. Read the approved views when present. Use full oriented image coordinates for the reference crop and canonical page coordinates for the evidence point. The numbered region's exact pixel membership defines its extent.
4. Write a version 1 result with both request identifiers, `assignments` and `unresolved`. Each proposed match contains `decision: "proposed"`, `page_id`, `label`, `character_id`, `state_id`, `part`, `page_point: [x,y]`, a reason and `references` entries specifying `reference_id` and `crop: [x,y,width,height]`. Order the target's selected reference first. When re-reviewing a provisional match, omit `confidence` to keep its recorded value or supply a number from 0 to 1 to update it. An explicit zero records zero confidence. A new match defaults to zero. Top-level provenance is optional. Account for every selected label exactly once. For an unknown identity supply an unresolved page, label and reason. For a known appearance supply both character and state, optionally label and part. Omit the label for an unseen part. For a flat mixing distinct materials, review the exact pixels, refine or revise the mask and prepare a fresh packet. A partly active label blocks preparation and identifies the page and label to refine.
5. Run `references correspondence-import --project .\Book --proposal .\Art\result.json --json`. Inspect the returned `mapping_path`, adjacent overlays and staged color patches. Agent-selected crops stay provisional in `work/references/correspondence-materials.json`; only selections retained through palette approval enter the canonical bank. Review any unresolved items and exclude them explicitly from scope or resolve them before claiming coverage. If an unresolved label conflicts with an earlier draft assignment, review the matching page and label in `work/references/palette-proposal.json`. Remove or correct that anchor in a copy, submit the copy with `palette propose --project .\Book --file .\Art\corrected-palette.json`, and prepare a fresh packet. Preserve the vision response separately if it provides additional provenance.
6. Select 1–64 distinct pages and set `--batch-size` to 1–256 labels (default 256). Start with positive `--batch 1` and keep the page set, source catalog and batch size consistent. After each import, prepare the next batch against the updated state, using `batch_count` to finish the selection. Import groups the assignments by character, state and part. Its material manifest permits 64 patch groups, 64 image entries in total across all groups, and 256 targets. A batch with 65 distinct parts may fail even when its label count is valid. Repeated references for one part can share a crop, so 256 targets using one sample may fit. If you need a smaller batch or different page set, prepare a fresh selection against the current project state and inspect the request IDs and labels anew. A request over 16 MiB must also be reduced. Compatible new samples can extend the same unedited, correspondence-owned provisional part. A manual or locked profile accepts attachment to an exact existing material. Use the explicit revision workflow for a change in evidence.
7. Review and lock an initial proposal with `palette lock --project .\Book`. When the project already has a locked palette, inspect the staged proposal and approve each changed appearance you accept with `palette revise --project .\Book --from-staged --character ren --state summer`, substituting its actual IDs. Omitting `--from-staged` selects the same reviewed draft when neither `--file` nor `--swatch` is given. Staged approval publishes the named appearance and rebases the remaining proposals and their material samples for later approval. An explicit `--file` takes a complete palette in which only the named appearance may differ. That route leaves the staged proposal at its previous revision. To preserve pending edits, reconcile a copy with the new locked palette and restage it with `palette propose --file` before approving them. Use `palette rebind-materials` for a coordinated change to existing region anchors. Run `masks hints --project .\Book --page p00001` to inspect approved region colors. Follow the [host workflow](host-image-tools.md#character-material-bindings) for reference-guided smooth-field rendering.

When no available tool can inspect the actual images, record agent-assisted correspondence as pending. If explicit assignments are available, use the manual route below. Keep genuine ambiguity unresolved.

### Explicit manual material assignments

Build masks and inspect each editable page to obtain current target labels. Put the reference images beside a UTF-8 JSON manifest. In an unmanaged project without a cast roster, the following example assigns a coat cropped from two images to label 2 on one page. Substitute the actual page ID and label from `masks inspect`.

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

For a managed appearance, use the original bytes of its human-accepted sheet, including the correct character and state. Copy the approved sheet locally beside the manifest. Measure a crop wholly within one approved view in full oriented sheet coordinates. The following example assumes the approved view contains `[2, 2, 4, 4]` and uses a coat region. Substitute the actual approved sheet and measurements.

```json
{
  "schema_version": 1,
  "parts": [{
    "character_id": "mira",
    "state_id": "winter",
    "part": "coat",
    "images": [{"path": "sheet.png", "crop": [2, 2, 4, 4]}],
    "targets": [{"page_id": "p00001", "label": 2}]
  }]
}
```

An import crossing approved view boundaries, using different sheet bytes, or naming a different managed appearance fails. If the sheet bytes change, register the revised sheet and obtain current human acceptance before importing material.

Images use portable paths relative to the manifest's directory. Absolute paths, parent traversal and symlinks are rejected. Supply an optional lowercase `sha256` on each image to pin the original file. The importer accepts still PNG, JPEG, WebP and TIFF through the page decoder. Coordinates are `[x, y, width, height]` in pixels **after EXIF orientation**. In an unmanaged project, omit `crop` to use the whole image. Embedded ICC profiles are not transformed. A manifest can contain 64 input patches, 64 image entries in total and 256 targets. Each image is limited to 32 MiB and 16 Mi pixels, each patch to 2 Mi pixels, and staged PNGs to 64 MiB.

For each crop, pixels below 50% opacity are ignored. The base color is a channel-wise 10% trimmed linear-light mean. Each distinct patch contributes one equally weighted base color to the part. Manual imports reject duplicate patches for the same part; agent correspondence may retain distinct source-crop identities for identical patch bytes while counting their color only once. When the Euclidean distance between any two patch colors exceeds 0.12 in OKLab, the import fails without changing the proposal or bank. Select a narrower crop or assign a separate costume or lighting state. Measurements assume sRGB and are not physical material estimates.

The material profile records the full image digest, crop, patch digest, accepted sample count and base sRGB. In 8-bit display units, `luma_range` and `chroma_range` are the 95th minus 5th percentile of weighted luma and RGB channel spread respectively. `mean_luma_step` is the mean absolute luma difference between adjacent opaque samples horizontally and vertically. The cropped PNG remains available with full reference detail, including alpha. Multiple characters may use the same source or patch with independent associations.

The import stages user-selected evidence and a provisional proposal. The explicit palette lock approves the colors and assignments, binds page, original geometry and mask identity, and records the approved colors in region evidence for native composition and QA. Existing manual swatches are preserved. For an existing imported part, set `"replace_existing": true` and give its full new list of images to propose changed evidence. Review and apply one changed character state per revision with `palette revise --project .\Book --character mira --state winter --file .\Book\work\references\palette-proposal.json`. Re-import explicit targets after mask changes and confirm the revised palette. All other required regions still need approved colors.

Native region-flat uses the approved base color and preserves source tone. For a capable external smooth-field host, prepare jobs with `jobs prepare --project .\Book --mode smooth-field --capabilities .\host-capabilities.json`. Each request identifies the relevant local PNGs, their SHA-256 hashes and a per-region material profile. A host can use the patches and measured chroma variation to choose smooth color modulation. The host must preserve source geometry, linework, shading and screentones. Agent vision supplies correspondence upstream. The native compositor applies reviewed base colors and retains the original tonal structure. The existing compositor and review gates remain authoritative.

Each host mapping includes its numeric label, source-space bounding box, a pixel inside the region, and a work-relative 16-bit label PNG with its SHA-256. The adapter verifies this file, selects pixels equal to the label, and registers the region mask with the same source transform. When multiple character bindings name the same physical patch path and digest, attach that PNG once and retain all association IDs. A request or prompt exceeding 16 MiB must be split by reducing targets or patches.

When mask edits change the region labels, include every affected character part in the new manifest and set `"replace_targets": true` for each part whose old target list must be replaced. Review the staged proposal, then run `palette rebind-materials --project .\Book`. This command changes only scoped material assignments and allows several states to be confirmed together. The replacement releases a prior matching assignment only when its page and exact labelled pixel membership still match. Reusing a numeric label for different pixels preserves a new manual assignment. Rebinding invalidates affected renders. Unrelated manual assignments remain intact.

Before using a material-guided host candidate, smooth-field composition checks the registered proposal for changes to protected samples, unsupported chromatic contours, damaged ink, structural edge mismatches and screentone-energy drift. A failed check leaves the earlier rendered artifacts intact. These numerical checks complement visual review.
