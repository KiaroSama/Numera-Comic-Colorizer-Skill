# Project color onto a translated edition

Use `guide project` when an approved color proposal and another edition share artwork. Import the original donor and target scans into separate projects. Each output pixel uses the target scan for its texture, linework and alpha. The proposal supplies channel attenuation. You can also use the same project and page as both inputs to register a proposal to its own original.

```sh
numera-comic-colorizer guide project --project translated --page p00001 \
  --donor-project original --donor-page p00001 --request registration/page.json --json
```

The default `--budget-mib 512` covers managed buffers for both editions, the proposal, masks and PNG output. If the command reports a budget error, check available memory before raising the limit. See [buffer accounting](performance.md).

Place the proposal PNG, three reviewed masks and request together. All file paths in the request are relative to its directory. Set each SHA-256 to the lowercase digest of the exact file bytes. Copy each canonical source digest from its imported `work/project.json`. Set `mask_sha256` to the current target `MaskSet.mask_sha256`, or `null` before building masks.

```json
{
  "schema_version": 1,
  "page_id": "p00001",
  "source_sha256": "<target canonical SHA-256>",
  "donor_page_id": "p00001",
  "donor_source_sha256": "<donor canonical SHA-256>",
  "mask_sha256": null,
  "guide": { "path": "proposal.png", "sha256": "<file SHA-256>" },
  "art": { "path": "target-art.png", "sha256": "<file SHA-256>" },
  "target_guard": { "path": "target-editorial.png", "sha256": "<file SHA-256>" },
  "donor_guard": { "path": "donor-editorial.png", "sha256": "<file SHA-256>" },
  "panels": [{
    "bounds": [0, 0, 800, 1200],
    "target": [[32, 32], [760, 40], [48, 1160]],
    "donor":  [[40, 28], [768, 36], [56, 1156]],
    "guide":  [[29, 33], [752, 40], [44, 1159]]
  }]
}
```

Use three corresponding, non-collinear landmarks on stable illustrated details for each panel. `target`, `donor` and `guide` list the same landmarks in the respective images' native pixel-center coordinates. For identity registration, use the same three points in all three arrays. `bounds` contains the target rectangle's left, top, width and height. For a spread with different shifts on its two halves, supply two disjoint target rectangles with independent landmarks. Pixels outside the rectangles or beyond the sampled source boundaries retain their original values. Reflected, overlapping and degenerate panel definitions fail validation.

Save all three masks as single-frame, native 8-bit grayscale PNGs with values 0 or 255. Disable conversion to a palette or 1-bit image on save. The generated support mask uses the same format. Mark each reviewed target artwork interior in `art`. In `target_guard`, mark target lettering, its antialias fringe, white balloons, gutters and publisher marks. In `donor_guard`, mark donor-only lettering and its fringe in the donor scan coordinates. The projector never samples the color of a marked donor glyph. It can recover a tint across that glyph when at least two opposing pairs of nearby unmarked samples agree on the color within the same target panel and material. A target stroke, mark, strong change in source tone or conflicting sampled hue can withhold recovery. The receipt counts color changes recovered this way. Target protection always wins, including current native mask protections when bound. Weak guide hue can tint positively marked pale fabric. Pure neutral samples keep the target tone. Strip negative-space paper from `art` before running the command.

`work/guides/<request-sha256>/` contains `candidate.png` in target coordinates and bit depth, binary `support.png` marking actual color changes, the original request and `receipt.json`. The receipt binds input images, masks, registration and output digests. Repeating an unchanged request verifies the existing bytes. To use a whole-page proposal in an active whole-page host job, place its `candidate_relpath`, `candidate_sha256`, pixel dimensions, expected artifact role and `is_original: true` in the normal result envelope and run `jobs ingest`. Use a whole-page color-proposal job with an identity transform. The projected pixels already occupy the destination grid. Host ingestion, smooth composition and final review check the archived request, donor, destination, masks, support and receipt before using the proposal. Continue with the normal review and export commands.
