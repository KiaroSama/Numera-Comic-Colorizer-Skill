# Host image tools and local exchange

The host chooses an available image tool, or the user supplies a local proposal. The Rust CLI does not contact image tools or require network access. Discover the tool's capabilities from its actual schema and documented behavior. Record observed support and unknowns in `HostCapabilities`; never infer mask polarity, forwarded references, size limits, original retrieval, seed support, or job semantics from a tool's label.

Before the palette is locked, `plan` previews the host route with zero bound references. After the lock, `plan` and `prepare_jobs` verify each eligible page's approved palette bindings. A missing or invalid locked palette or required reference blocks planning and leaves the previous plan in place.

`prepare_jobs` counts unique image attachments by `(relpath, sha256)` for each page. Several character associations can share one PNG. `plan` previews the route for the largest per-page attachment count. A route selects `awaiting_host_render` if its count exceeds `HostCapabilities.max_references`, if there are attachments and the limit is unknown, if source-edit support is unknown, or if original retrieval is unconfirmed. The request keeps the full reference set. Job preparation reads the current project, locked palette and style together after it receives the capability record. A waiting route cannot reserve an attempt. Prepare a new request once the host can take the job. A capability record needs a tool identity, schema evidence and a UTC observation time ending in `Z`. If a request exceeds the limit, use a capable host or prepare a local proposal. Verify forwarded inputs before treating them as evidence.

If the route can proceed, use native-mask source editing when you can verify source and mask inputs. If the tool accepts the source but no verified native mask, request a source-conditioned proposal and enforce the mask during local composition. If source input is unavailable, use a palette-only route or local input. A `palette_sheet` remains valid palette evidence, but it cannot be used as a spatial `smooth-field` proposal even if its image dimensions happen to match the page. Use reviewed swatches with local `region-flat` composition or obtain a source-bound page proposal.

## Dimensions and source art

Keep the colorized page's exact source pixel dimensions (`width x height`). Do not resize or crop the page or distort its aspect ratio. Apply color only. Leave source line art, textures, screentones, hatching, and object shapes untouched; never redraw or restyle them.

For a known host preset, use `jobs prepare --target-size <WIDTHxHEIGHT>` to record the expected mapping before submission. If the request does not already declare the host's fixed-size mapping, record the verified mapping in the optional `RenderJobResult.declared_transform` as `UniformScalePad` (`uniform_scale_pad` in JSON). Record the actual scale and padding; do not infer them from size alone or edit an existing request. Ingestion checks the mapping and the returned dimensions. It quarantines undeclared size mismatches and nonuniform scaling when the larger scale divided by the smaller exceeds `1.01`. `compose-v2` registers a valid proposal to the exact `(page.width, page.height)` before applying color to the source.

## Character material bindings

Reviewed region colors also reach the host when no palette anchor exists. A resolved row with explicit RGB and no character/state/swatch uses `swatch_key: "manual-rgb"`, with null character and state and no material or reference association. This key is a transport marker for the reviewed RGB, not a new palette entry. A named manual row keeps its real character, state and swatch, must match the approved locked color, and must satisfy the current cast or declared non-cast prop approval. A manual color does not establish an image crop or primary material; an approved anchor supplies those associations. Unresolved rows do not receive invented colors.

Source-edit requests bind these colors to the verified source-sized PNG16 label raster, exact region bounds and an interior pixel. Palette-only requests retain the colors and omit spatial targets. Repeated preparation against the same inputs reuses the immutable request. A corrected color or target produces a new request; a stale request cannot spend a fresh attempt. Keep existing pending attempts reconcilable and retain successful historical candidates and render receipts. A missing prompt still permits a matching cancellation or failure without an image. Restore the original prompt before submitting an image or retrying. Historical empty mappings alone do not require regenerating a valid reviewed render; its original source, mask, region evidence, palette and attempt provenance must still pass the publication checks.

Compare the saved prompt and mappings with the reviewed colors before submission. If either is stale, prepare a fresh request and keep both records. Composition prefers a verified result covering every resolved label. It can use a compatible older result when no complete candidate is ready. A conflicting color rules out the older result. A damaged receipt disqualifies that result. Keep it for diagnosis.

If composition reports two equally eligible jobs, compare their original proposals against the approved colors and page geometry. Choose the job ID you reviewed and rerun `compose --project <path> --mode smooth-field --job <job-id>`. Repeat `--job` once for each additional contested page. A verified complete result takes priority. In that case, choosing a lower-priority job returns `selected job is ineligible` without checking its archived receipt. Verify the chosen ID in the render evidence before visual review.

If composition reports a JSON error or a request filename mismatch, pause writers and inspect the records read-only. A command-line choice can concern a different page. The failure can also occur before selection.

1. Look for `render job <job-id>` in the diagnostic, even if you omitted `--job`. The CLI uses IDs of the form `job-<sha256>`. For a filename mismatch the reported ID comes from the filename. Use it to locate the file and verify its identity against the saved preparation or submission record.
2. Inventory **every JSON file directly under `work/jobs/`**, including hidden files, copies and files absent from the job list. Check regular files individually with a local JSON reader. Leave links and unexpected file types untouched. A misplaced file can block all pages. The request reader considers names with a single dot ending in `.json`, except `plan.json`. It can reject both a malformed draft and a valid duplicate whose name disagrees with the embedded ID. An unrelated filename may be absent from the error.
3. Check **each request file**, including unrecorded ones, against `schemas/render-job.schema.json` from the matching platform ZIP. Use a local, read-only JSON Schema validator with Draft 2020-12 support and external lookups disabled. Apply this schema only to requests. A draft containing `{}` is valid JSON but lacks all required request fields. Also check field types and nested values. For example, `mask_rev` must be an integer. The CLI's request reader remains the final check.
4. Cross-check the request `<job-id>.json`, its `render_job_id` and its `page_id` against the saved records. Compare the latest `attempt_id` in `<job-id>.attempts.json` with the active receipt in `<job-id>.candidate.json`. Compare any matching archive at `<job-id>.<attempt-id>.candidate.json` with that receipt. For example, the ID before `.attempt-0001.candidate.json` can help locate a job even if its archive fails to parse.
5. Leave uncertain files in place. A schema violation alone does not authorize moving a file. If a file is confirmed unrelated and you have permission to move it, preserve its exact bytes in a private location outside the project. Record its original relative path and verify its SHA-256 before isolating it from `work/jobs/`. Keep the preserved file. An absent log entry alone proves nothing about ownership.
6. For a damaged job record, preserve the damaged bytes separately and restore only the verified original for that job and attempt. If the match is uncertain or the error lies elsewhere, stop and obtain the missing evidence. Recheck `status` and the original operation once the records are consistent. Never edit a receipt or submit a new attempt to repair the history.

Read `region_mappings` and their `materials` from the immutable request. Each material sample identifies a supplied PNG patch, its reference association and digest, and measured color/texture descriptors. Group attachments by `(relpath, sha256)`, attach each physical image once, and retain every association ID when explaining which character/state/part it represents. Verify each file against its recorded digest before submission.

For each page and region, use `selected_material_ref_id` as the primary material and match it to the sample and verified job attachment carrying that ID. The other samples support the same material profile. The normal prompt carries all region selections. A repair prompt carries the selection for the region under repair. If a legacy request omits the primary and lists several material samples for a region, prepare a new job before submitting it. Keep prior requests and attempt receipts intact. A historical mapping with one material sample is unambiguous. Plain palette mappings can omit the primary.

For a source-edit mapping, verify `target.labels_relpath` against `target.labels_sha256`. Decode that source-sized 16-bit label PNG and select exactly the pixels equal to `target.label`. Check the stated bounds and interior pixel against that selection. Use those pixels as the region mask when the host supports one; otherwise supply the source-space bounds, verified point, and explicit character/part assignment as spatial guidance. Apply the request's declared transform to any forwarded region mask or coordinates. Do not change the canonical page or treat a bare numeric label as a location. A palette-only route omits target geometry and must not be treated as a page edit.

Use the approved base color and the actual patch as appearance evidence. `chroma_range` can guide smooth color variation. `luma_range` and `mean_luma_step` describe contrast and grain in the reference; they are not permission to replace target luminance, redraw a material pattern, or add high-frequency detail. Keep source shading, ink, screentones, hatching, and protected samples. Native region-flat applies the base color; reference-conditioned material appearance requires a capable host. For agent-assisted identity and crop selection, complete [visual correspondence and palette approval](reference-research.md#supplied-character-artwork) before planning the job.

Numeric mappings that no longer match current resolved page evidence are withheld. After mask edits, prepare fresh correspondence evidence or supply explicit current targets. When replacing prior material assignments, follow the reviewed manual replacement and `palette rebind-materials` workflow. Reduce the number of patches or targets if the request exceeds the documented 16 MiB exchange limit.

## Submit, retrieve, and ingest

Before planning or starting a submission, record a nonblank tool name, nonblank schema evidence and an RFC 3339 observation timestamp in UTC ending in `Z`. Omit an unknown model name. An invalid observation leaves the submission budget available for a corrected snapshot.

1. For material-guided rendering, use `plan --project <path> --capabilities <path> --mode smooth-field` and `jobs prepare --project <path> --capabilities <path> --mode smooth-field`. Read the immutable `RenderJobRequest` and bind the page, crop rectangle, source digest and dimensions, transform, region IDs, approved reference set, and mask/palette/style/scene revisions.
2. Confirm permission to send the actual inputs to the destination. Run `jobs begin-attempt --project <path> --job <id> --capabilities <path>` before any tool call. Keep its attempt ID, and reuse the same request key for that attempt if the host supports one. Respect the job budget and the one-pending default per coordinator.
3. Track the external handle and status against that attempt if the host exposes them. On an unknown outcome, reconcile the original attempt before considering any new submission. The default job budget is three attempts. See [recovery](recovery.md).
4. Save original returned bytes under the local work root. Supply exactly one original in the requested role. If the host returned two alternatives, choose the reviewed one before ingestion. Previews, thumbnails, remote paths, and URLs are not local originals. Verify file type, decoded dimensions, page and crop identity, declared transform, and the artifact's role. Keep sanitized provenance and report values the tool did not expose as unknown.
5. Run `jobs ingest --project <path> --result <path>`. `StateUpdated` records status only, `CandidateReady` records the validated artifact for its declared role, and `Quarantined` blocks the candidate. Composition additionally requires a successful attempt and an eligible spatial role; a stored partial result or palette sheet does not satisfy that requirement. Reconcile missing artifacts before proceeding.

For a live reference-guided job, create a local forwarding receipt beside the run evidence, for example `work/host-forwarding/<render-job-id>/<attempt-id>.json`. Use the exact job and attempt IDs from the local job record after validating that each is a safe single path component. Refuse to replace an existing file for the same pair. This operator evidence is separate from the ingest contract. Record what the actual tool call supplied:

| Receipt field | Evidence to retain |
| --- | --- |
| Request and attempt | Immutable render job ID and request file digest, returned attempt ID, observed tool/model identity and actual external handle when available |
| Source | Verified canonical path and local SHA-256, actual source input slot or returned asset ID, and source crop/dimensions |
| Patches | Each unique forwarded path and SHA-256, actual slot or asset ID, and all corresponding reference IDs with character, state, part and target label. Mark the selected primary association for each region. |
| Geometry | Verified 16-bit label-raster digest, exact label membership or source-space bounds and interior point, verified mask polarity where applicable, and the transform applied to all spatial inputs |
| Returned original | Original asset ID or sanitized tool receipt when available, local original path, measured dimensions and SHA-256, artifact role, successful attempt and actual status |

Submit the canonical source as the geometry input. The correspondence overlay is a diagnostic. Record `unknown` for unavailable provenance. A local SHA-256 identifies bytes in the workspace; an actual sanitized invocation receipt or returned attachment identity documents forwarding. Claim only the coverage those records support. Keep credentials and signed URLs out of shared receipts. If forwarding or original recovery cannot be established, keep the live verdict pending. Once successfully ingested, use `compose --mode smooth-field --device auto`, then run QA, artifact-bound visual review, lossless export and `qa package`. Record the local backend and adapter actually observed, including any fallback reason. A remote device is unknown unless the tool reports it.

Keep the original candidate, immutable job, successful attempt history, capability snapshot, prompt pack, archived receipt, and bound reference files until publication is complete. QA, review, and export revalidate this provenance for a saved `smooth-field` render. New render evidence binds the exact job and attempt; legacy evidence requires one unambiguous matching receipt. Restore accidentally changed reference files from their exact verified bytes, or recompose and review from corrected inputs. Do not manufacture a receipt, change an artifact's declared role, or waive the gate to make an old render publishable.

## Prompt templates

### Source editing with a native mask

```text
Edit [source crop, digest, page rectangle] using [mask file, revision, verified polarity]. Color [regions] from [approved swatches and references], applying [scene light]. Keep source coordinates, proportions, ink, text, texture, and tonal detail. Do not modify protected or uncertain pixels. Return the original proposal with decoded dimensions and crop identity. Follow the transform declared in the request.
```

### Source-conditioned color proposal without a native mask

```text
Use [source crop, digest, page rectangle] for geometry and tone. Propose color for [region IDs and locked swatches] under [scene light]. Keep every edge in source coordinates and do not redraw, add detail, or alter crop bounds. Return the original proposal with its dimensions. Follow the transform declared in the request. Local masks determine what can be applied.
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
Correct [defect code] for [page, region, crop and current artifact revision] using [selected_material_ref_id for that region and its verified attachment] when the request binds material samples. Retain passing areas and the original composition. Return the original repair candidate using the transform declared in the request. Name any affected dependency. Do not approve the repair. Request fresh Stage 5a review after local recomposition.
```

### Final visual review

```text
Open every full rendered page and every required crop beside [source and masks]. Compare ink, text, tonal detail, bleed, boundaries, character state, palette, and adjacent-page continuity. Return per-item Pass/Fail with current artifact digests and exact defect codes. Review is read-only on art, masks, and palettes. Delivery cannot waive failures or missing evidence.
```
