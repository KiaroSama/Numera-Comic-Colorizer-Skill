# Host image tools and local exchange

The host chooses an available image tool, or the user supplies a local proposal. The Rust CLI does not contact image tools or require network access. Discover the tool's capabilities from its actual schema and documented behavior. Record observed support and unknowns in `HostCapabilities`; never infer mask polarity, forwarded references, size limits, original retrieval, seed support, or job semantics from a tool's label.

Choose the narrowest supported route. Use native-mask source editing when you can verify source and mask inputs. If the tool accepts the source but no verified native mask, request a source-conditioned proposal and enforce the mask during local composition. If source input is unavailable, use a palette-only route or local input. For a reference cap, prioritize the references that support that task, document omissions, and split the work or stop if losing a reference would make the route unreliable. Verify forwarded inputs before treating them as evidence.

## Submit, retrieve, and ingest

1. Use `plan --project <path> --capabilities <path>` and `jobs prepare --project <path>`. Read the immutable `RenderJobRequest` and bind the page, crop rectangle, source digest and dimensions, transform, region IDs, approved reference set, and mask/palette/style/scene revisions.
2. Confirm permission to send the actual inputs to the destination. Run `jobs begin-attempt --project <path> --job <id> --capabilities <path>` before any tool call. Keep its attempt ID, and reuse the same request key for that attempt if the host supports one. Respect the job budget and the one-pending default per coordinator.
3. Track the external handle and status against that attempt if the host exposes them. On an unknown outcome, reconcile the original attempt before considering any new submission. The default job budget is three attempts. See [recovery](recovery.md).
4. Save original returned bytes under the local work root. Previews, thumbnails, remote paths, and URLs are not local originals. Verify file type, decoded dimensions, page and crop identity, declared transform, and the artifact's role. Keep sanitized provenance and report values the tool did not expose as unknown.
5. Run `jobs ingest --project <path> --result <path>`. `StateUpdated` records status only, `CandidateReady` allows the candidate into local composition, and `Quarantined` blocks the candidate. Partial results are not complete evidence; reconcile missing artifacts before proceeding.

## Prompt templates

### Source editing with a native mask

```text
Edit [source crop, digest, page rectangle] using [mask file, revision, verified polarity]. Color [regions] from [approved swatches and references], applying [scene light]. Keep source coordinates, proportions, ink, text, texture, and tonal detail. Do not modify protected or uncertain pixels. Return the original proposal with decoded dimensions, crop identity, and any transform.
```

### Source-conditioned color proposal without a native mask

```text
Use [source crop, digest, page rectangle] for geometry and tone. Propose color for [region IDs and locked swatches] under [scene light]. Keep every edge in source coordinates and do not redraw, add detail, or alter crop bounds. Return the original proposal with its dimensions and any transform. Local masks determine what can be applied.
```

### Palette-only generation

```text
Return labeled swatches for [character/state, material keys, evidence, palette and style revisions]. Separate base colors from [scene light]. Mark unresolved swatches. Return an original palette sheet; do not generate a page or claim that the source was edited.
```

### Reference search brief

```text
Research [unresolved character, series and edition, state, material, and target swatches] in evidence priority order after checking user locks and local pages. Use no more than three rounds for this character. Open the actual source page for each candidate. A thumbnail alone cannot establish canon. Return provenance and relevant crops with edition, state, lighting, and uncertainty clearly recorded.
```

### Source-region mapping

```text
Inspect [source page and native crop]. For [region IDs], return source-pixel boundaries, character/state, material and swatch key, mask revision, and any protected or uncertain edge. Show the overlay at source size. Do not move an uncertain edge into the editable area without evidence.
```

### Single targeted color repair

```text
Correct [defect code] for [page, region, crop and current artifact revision] using the supplied approved evidence. Retain passing areas and the original composition. Return the original repair candidate and its transform; name any affected dependency. Do not approve the repair. Request fresh Stage 5a review after local recomposition.
```

### Final visual review

```text
Open every full rendered page and every required crop beside [source and masks]. Compare ink, text, tonal detail, bleed, boundaries, character state, palette, and adjacent-page continuity. Return per-item Pass/Fail with current artifact digests and exact defect codes. Review is read-only on art, masks, and palettes. Delivery cannot waive failures or missing evidence.
```
