# Six-stage colorization workflow

Use the same stage order for a single page, chapter, or book. Stage 5 has two roles: review and repair. In sequential mode the coordinator changes roles and records `sequential_role_pass`; record `independent_agent` only when a distinct worker performed the review. The coordinator integrates all canonical changes.

| Stage | Role | Inputs and required result |
| --- | --- | --- |
| 1 | Reference & Character Color Planner | Read the source in order, identify character states, and prepare a ranked reference bank with conflicts and uncertainty marked. |
| 2 | Protection & Color Layout Planner | Inspect full source pages and native-scale crops. Map source regions and verify masks before requesting colors. |
| 3 | Reference, Palette & Style Review Agent | Verify references and region assignments; approve the versioned `ColorBible`, `StyleLock`, and scene decisions needed for application. |
| 4 | Color Application Agent | Prepare typed jobs, validate host or local candidates, and compose on the immutable canonical source. |
| 5a | Adversarial Color & Preservation Reviewer | Open every full rendered page and every required crop. Record artifact-bound findings; read-only on art, masks, and palettes. |
| 5b | Targeted Color Defect Repair Agent | Repair only failed regions or their necessary dependencies, then return new artifacts to 5a. The repairer cannot approve its own repair. |
| 6 | Final Continuity & Delivery Agent | Verify the current machine and visual evidence, check continuity across adjacent pages, and reopen each exported package. This role cannot waive failures. |

Pass current source hashes, page order, region IDs, character state, palette/style/scene revisions, and unresolved decisions at each handoff. When an earlier decision changes, reopen dependent work only. If Stage 5a finds no defects, record that 5b had no repairs to make.

## Stage 1: Reference search brief

```text
Identify [series and edition], [character, aliases and distinguishing features], and [costume/state]. Resolve [missing swatches] using existing user locks and local colors first. If authorized, search in evidence priority order for up to three rounds per unresolved character. Open each candidate's actual source page. A thumbnail alone is never canon. Record provenance, edition, state, lighting, target region, and the evidence behind each proposed swatch. Mark conflicts and unknowns; stop at the search cap.
```

## Stage 2: Source-region mapping

```text
Use source page [page ID, digest, dimensions] and inspect crop [rectangle in page coordinates]. Map [region IDs] to character/state and material. Report each region's native-pixel boundary, its swatch key, and protected or uncertain edges. Verify the overlay at native size. Leave ambiguous boundaries out of the editable set. Do not change the source.
```

## Stage 3: Reference, palette, and style review

```text
Compare [reference IDs and opened source pages] with [character/state and source region mappings]. Separate base colors from lighting. Check swatch evidence, conflicting editions, restrained saturation, preserved shadows and line detail, and calibration pages. Return lock-ready decisions with evidence or identify the blocked regions before Stage 4.
```

## Stage 4: Color application prompts

Populate the placeholders from `RenderJobRequest`; do not invent missing capabilities or revisions. Use one of these routes under [host exchange and retrieval rules](host-image-tools.md).

### Source editing with a native mask

```text
Use source crop [page ID, rectangle, digest] and native editable mask [mask revision and verified polarity]. Propose color only for [region IDs, locked swatches, scene lighting]. Preserve source geometry, linework, text, screentones, and shading. Do not paint protected or uncertain areas. Return the original color proposal at the requested dimensions; report any transform.
```

### Source-conditioned color proposal without a native mask

```text
Use source crop [page ID, rectangle, digest] as the geometry and tone guide. Propose color for [region IDs, swatches, scene lighting]. Keep the crop bounds, coordinates, proportions, ink, and shading unchanged. Return the original proposal with dimensions and any transform. The local compositor applies the masks.
```

### Palette-only generation

```text
Return labeled swatches for [character ID, state ID, material keys, approved evidence]. Follow [palette and style revisions] and keep scene lighting separate from the base colors. Label unknowns and conflicts. Return the original palette sheet; do not draw, reconstruct, or pretend to recolor the source page.
```

## Stage 5b: Single targeted color repair

```text
Repair only the failure [exact defect code] on [page ID, region ID, rectangle, artifact revision]. Inspect the failed comparison, current mask and approved swatch before choosing a fix. Keep all passing regions and base palette decisions unchanged unless the defect proves a dependency is wrong. Return the repaired candidate and touched dependencies. Request a new pack and send it to Stage 5a. Do not approve the repair.
```

## Stages 5a and 6: Final visual review

```text
Use [source, rendered pages, required crop pairs, mask overlays, QA findings and current digests]. As Stage 5a, open every full rendered page and every required crop. Compare them to source art and check ink, lettering, tone detail, bleed, region identity, palette, and scene lighting. Record each required item with its current receipt and Pass/Fail verdict; treat missing evidence as unfinished. Do not edit art, masks, or palettes. As Stage 6, use those fresh receipts, check continuity across adjacent pages and state changes, then require passing package readback before calling delivery verified. Do not waive any failure.
```

For a user-authorized editorial translation or text review, use the [editorial handoff](editorial-handoff.md) before drafting and before independent review. Each editorial agent loads all four writing skills and their complete guides; ordinary color-only agents continue to protect existing lettering.
