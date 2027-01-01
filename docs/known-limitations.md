# Known limitations

## External tools and local inputs

The Rust CLI works with local files. Image generation, source editing, and web reference searches belong to the host agent. The CLI does not call providers or download their results. A host must retrieve original files and place them under the local workspace. A preview, thumbnail, or remote URL is not an original artifact. For a known fixed-size preset, use `jobs prepare --target-size <WIDTHxHEIGHT>`. An explicit `UniformScalePad` in `RenderJobResult.declared_transform` can describe the actual preset when the host can verify its scale and padding. Ingestion quarantines undeclared size mismatches and scale ratios above `1.01`. Accepted proposals are registered to the exact source dimensions; a valid mapping does not excuse redrawn content. Hosted CI uses local fixtures and does not establish compatibility with a live provider. For an opt-in check, follow the [source-bound live-host smoke procedure](verification.md#opt-in-source-bound-live-host-smoke), then run `cargo run --locked -p xtask -- evaluate --live-results <manifest>` using the original-byte SHA-256 hashes in the job evidence. Redact secrets from any evidence you share.

## Protection and reading order

The geometric protection checks have synthetic test coverage. Handwritten manga SFX, signatures, watermarks, and unusual layouts need visual inspection; the mask can miss them or cover editable art. Inspect the overlays, revise the mask with `masks revise --project <path> --page <id> --override <file>` where needed, then run QA and review again.

Import stores `reading_direction` in `project.json`, keeps source order, and preserves spreads as single pages. Set `--reading-direction <ltr|rtl>` explicitly if the `ComicInfo.xml` metadata is absent or wrong.

Supply `r` or `r_png` to retain semantic region labels, particularly when making pixels editable. `r_png` is 8-bit, so use an inline `r` array for region IDs above 255. To clear a false positive before review, set `allow_false_positive_removal: true` and supply `--reason` or a nonblank JSON `reason`. The correction can remove only untouched automatic protection. A prior label edit or correction leaves the remaining automatic pixels eligible. `masks build` still refuses to overwrite confirmed or manually added protection after a semantic-only edit. Use `masks revise`. If a legacy manual revision lacks `auto_p_relpath`, the tool cannot reconstruct its provenance.

On a page dominated by blank paper, the ordinary protection check still measures editable coverage across the full page. After inspecting the source and tracing its subjects, add a `reviewed_artwork` object to the `masks revise` override to measure coverage against that artwork:

```json
{
  "reviewed_artwork": {
    "page_id": "p00001",
    "source_sha256": "<canonical page SHA-256>",
    "prior_mask_sha256": "<current mask SHA-256 from masks inspect>",
    "reviewer": "artist-1",
    "reason": "Four portraits are surrounded by unprinted paper.",
    "mask_png": "subjects.png",
    "mask_sha256": "<SHA-256 of subjects.png>"
  }
}
```

Trace the complete subjects, including their enclosed white detail, in a page-sized 8-bit grayscale PNG. Use 255 inside and 0 outside. Every editable pixel must lie inside the trace. Coverage counts all traced pixels and all source pixels except opaque, exactly white pixels connected to the page edge by four-neighbor steps. Only editable pixels with positive alpha on the remaining artwork earn coverage. The usual 20% threshold and all text, ink, and protected-pixel checks still apply. The inspection output preserves both the whole-page statistics and the reviewed counts. A later `masks revise` requires current evidence to use the scoped measurement again. A label-only region remap can retain the original review after verifying the source and all four protection and authorization planes. Its receipt identifies the preceding mask.

`compose-v2` checks local shading at multiple scales and QA compares ink contrast against the allowed baseline. Visual review is still required for ambiguous art.

## Delivery compression

`export` defaults to `--quality lossless`. It writes a lossless PNG folder, CBZ, or Flate-compressed raster PDF. The optional JPEG levels are `very-low` (50), `low` (68), `medium` (82), and `high` (92). They use pure Rust JPEG encoding only for delivery: `.jpg` pages in folders or CBZ, and `DCTDecode` raster streams in PDF. Export leaves originals and approved working renders untouched.

Use `lossless` when the recipient needs exact decoded pixels. `qa package` detects the encoding and reports `lossless_verified: true` only after verifying exact pixel equality. For JPEG delivery it checks page count, natural order, exact dimensions, valid decoding, and bounded RGB fidelity, and reports `lossless_verified: false`.

## Archives and allocation limits

Folder imports read images from the selected level. An omitted subdirectory appears with a trailing slash in `omitted_input_entries`. Metadata directories and the active output directory are excluded. Archives can contain nested page paths.

Keep a trusted copy of the input CBZ or CBR. Resume verifies the extracted page originals referenced by the manifest. It has no independent digest for the entire retained archive or its sidecars.

Tests cover malformed CBR rejection and byte-exact import from real RAR4 store and WinRAR 7.23 RAR5 archives. The Rust reader does not call `unrar`. Import rejects incomplete chapters with unsupported page files by default. An OS file lock protects import. A retry removes promoted hard links from an interrupted import and keeps independently created destination files, even when their bytes match. After publication it retires verified staging links while preserving the committed pages. If recovery reports an unexpected staging entry, move your own files out of the staging directory and retry.

Mixed-page classification is a raster heuristic, not panel or character recognition. Binary black-and-white art contributes to the existing monochrome-art threshold only in tiles without detected chromatic artwork where at least one quarter of visible pixels are opaque near-black neutral samples and at least one quarter are opaque near-white neutral samples. Blank gutters, sparse ink and transparent samples alone do not qualify. Existing chromatic protection is unchanged; review uncertain page classes and masks before recoloring.

An interrupted CLI import through v1.2.2 could leave a mixed page marked `colored`, causing correspondence and composition to skip editable artwork. If an older import stopped after creating `project.json`, keep that workspace and reimport the same source into a fresh directory with the original import options. Compare the page classes and canonical hashes with `status --json` before rebuilding affected masks and references. An existing revision number alone cannot identify an interrupted import.

CBZ export keeps only the [ten supported `ComicInfo.xml` fields](compatibility.md#supported-formats), then regenerates `PageCount` and `BlackAndWhite=No`. Unsupported fields such as `Publisher` and XML comments do not survive export.

PDF export preserves physical page geometry, including the effective crop and per-page `/UserUnit`. `qa package` checks the normalized geometry and raster placement. Editable PDF vectors and text do not survive rasterization. For saved projects with `geometry_version < 3`, export and package verification compare the media box, rotation, and crop to the retained original. Matching cropped and uncropped pages still work. If a project omitted a crop or failed to apply a nondefault `/UserUnit`, both operations stop. Reimport the source and redo the masks and review.

Artifact transactions recover failed commands and interrupted processes. File contents are flushed before completion; directory synchronization is performed where supported by the platform. This is not a claim of resilience against arbitrary storage-device failure. If recovery reports a missing or corrupt backup, preserve the transaction directory and diagnose that error rather than deleting its only recovery copy.

Password-protected and split RAR `.cbr` archives are unsupported. Deterministic tests cover clean rejection of encrypted and multi-volume RAR headers without leaving partial project state. Unusual legacy RAR compression filters remain untested.

The importer caps decoded images at 33,554,432 pixels. The archive reader caps supported page counts at 4,096, member output at 128 MiB, and total output at 2 GiB. `masks revise` still caps the override JSON at 16 MiB and returns `BUDGET_EXHAUSTED` for oversized inline arrays. For large pages, use `p_png`, `e_png`, `u_png`, `a_png`, or `r_png` to reference non-symlink grayscale PNGs relative to the override file. These limits do not measure throughput or total process memory.

Reference images have separate limits of 32 MiB per file and 16,777,216 decoded pixels. Both apply to the entire original before cropping, and multi-frame files are rejected. Each measured material crop is limited to 2,097,152 pixels after decoding. A small crop cannot make an oversized source readable. Prepare a supported still reference within these bounds outside the importer. If the appearance is managed by cast approval, use the accepted sheet bytes or obtain approval for a revised sheet.

## GPU evidence

[Snyk advisory SNYK-RUST-NAGA-7251687](https://security.snyk.io/vuln/SNYK-RUST-NAGA-7251687) flags the shader parser in `naga` 31.0.1. Snyk lists no fixed version. The GPU kernel compiles only the bundled `compose.wgsl`. Pages, masks and palettes supply numeric buffers. The CLI accepts no shader text or shader path. The `shader_boundary` regression checks the shader creation site without a GPU. Reassess this exposure before adding any shader loading path or changing the GPU dependency.

Earlier parity runs on an NVIDIA GeForce RTX 4070 Ti used DX12 (`32.0.16.2124`) and Vulkan (`NVIDIA 621.24`). Both preserved protected samples exactly; editable RGBA8 and RGBA16 samples differed by at most one least-significant bit. The 512 MiB default covers managed buffers in composition and guide projection. Total process memory can be higher because codecs, drivers and the allocator need extra space. [Performance](performance.md) separates buffer accounting from earlier debug timings.

Forced OS driver-reset recovery and non-NVIDIA GPU vendors were not exercised locally. Hosted CPU CI does not verify GPU parity. On a physical GPU workstation, run `doctor --json` from the verified binary and `cargo test --locked -p colorizer-gpu --test parity -- --nocapture` from the matching source checkout. Count only backends that ran on hardware; a software adapter or CPU fallback does not qualify. See the [workstation procedure](verification.md#opt-in-gpu-workstation-check) and [four-target CI history](verification.md#github-actions-ci-and-security-workflows).

## Review and retry limits

One host may perform the logical review roles in declared sequential mode. After a repair, it must record a fresh Stage 5a pass for the revised artifacts. Authorized parallel mode uses independent reviewers, one coordinator who alone writes canonical state, and an initial cap of two workers. A repair worker cannot approve their own repair as independent review.

A job allows at most three deliberate attempts. A failed or cancelled submission does not reopen a locally accepted page. Use `repair reopen` only when you want to discard the current render and review revisions. Reconcile an unknown outcome before retrying. Live `A22` tracks local export and source-bound original ingestion separately. A valid offline export leaves `A22` at `pending_live_host`. A host attestation does not authenticate the provider. See [verification](verification.md) for recorded test evidence.

Completed search and repair receipts survive resume. The limits are three searches per character state and three repairs per region. Planning does not spend a repair round. Keep the coordinator’s `work/batch-generation.json` with the chapter. A restored or incomplete plan needs a new generation and new receipts. Final export has no `--force` bypass. Use `preview` for unfinished pages; it writes marked PNG directories that do not satisfy the export checks.

## Release and diagnostics

The protected signing workflow binds archives to the release tag's commit. Four packages include a CLI for Windows or Linux on x64 or arm64. The two plugin-only ZIPs require a separate platform package to run commands. The README is English only. CLI run diagnostics show UTC timestamps in the console and project logs.
