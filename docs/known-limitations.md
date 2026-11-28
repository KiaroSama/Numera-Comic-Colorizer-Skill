# Known limitations

## External tools and local inputs

The Rust CLI works with local files. Image generation, source editing, and web reference searches belong to the host agent. The CLI does not call providers or download their results. A host must retrieve original files and place them under the local workspace. A preview, thumbnail, or remote URL is not an original artifact. The fixture exchange does not establish compatibility with a live provider.

## Protection and reading order

The geometric protection checks have synthetic test coverage. Handwritten manga SFX, signatures, watermarks, and unusual layouts need visual inspection; the mask can miss them or cover editable art. Inspect the overlays, revise the mask with `masks revise --project <path> --page <id> --override <file>` where needed, then run QA and review again.

Import stores `reading_direction` in `project.json`, keeps source order, and preserves spreads as single pages. Set `--reading-direction <ltr|rtl>` explicitly if the `ComicInfo.xml` metadata is absent or wrong.

Supply `r` as a pixel array to maintain semantic region labels in a mask override, particularly when making pixels editable. To clear a false positive before review, set `allow_false_positive_removal: true` and supply `--reason` or a nonblank JSON `reason`. The correction can remove only untouched automatic protection. A prior label edit or correction leaves the remaining automatic pixels eligible. `masks build` still refuses to overwrite confirmed or manually added protection after a semantic-only edit. Use `masks revise`. If a legacy manual revision lacks `auto_p_relpath`, the tool cannot reconstruct its provenance.

`compose-v2` checks local shading at multiple scales and QA compares ink contrast against the allowed baseline. Visual review is still required for ambiguous art.

## Delivery compression

`export` defaults to `--quality lossless`. It writes a lossless PNG folder, CBZ, or Flate-compressed raster PDF. The optional JPEG levels are `very-low` (50), `low` (68), `medium` (82), and `high` (92). They use pure Rust JPEG encoding only for delivery: `.jpg` pages in folders or CBZ, and `DCTDecode` raster streams in PDF. Export leaves originals and approved working renders untouched.

Use `lossless` when the recipient needs exact decoded pixels. `qa package` detects the encoding and reports `lossless_verified: true` only after verifying exact pixel equality. For JPEG delivery it checks page count, natural order, exact dimensions, valid decoding, and bounded RGB fidelity, and reports `lossless_verified: false`.

## Archives and allocation limits

Tests cover malformed CBR rejection and byte-exact import from real RAR4 store and WinRAR 7.23 RAR5 archives. The Rust reader does not call `unrar`. Import rejects incomplete chapters with unsupported page files by default. An OS file lock protects import, and the next import can recover abandoned staging.

CBZ export keeps only the [ten supported `ComicInfo.xml` fields](compatibility.md#supported-formats), then regenerates `PageCount` and `BlackAndWhite=No`. Unsupported fields such as `Publisher` and XML comments do not survive export.

PDF export preserves physical page geometry, including the effective crop and per-page `/UserUnit`. `qa package` checks the normalized geometry and raster placement. Editable PDF vectors and text do not survive rasterization. For saved projects with `geometry_version < 3`, export and package verification compare the media box, rotation, and crop to the retained original. Matching cropped and uncropped pages still work. If a project omitted a crop or failed to apply a nondefault `/UserUnit`, both operations stop. Reimport the source and redo the masks and review.

Artifact transactions recover failed commands and interrupted processes. File contents are flushed before completion; directory synchronization is performed where supported by the platform. This is not a claim of resilience against arbitrary storage-device failure. If recovery reports a missing or corrupt backup, preserve the transaction directory and diagnose that error rather than deleting its only recovery copy.

Unusual legacy RAR compression filters, encrypted headers, and split volumes remain untested.

The importer caps decoded images at 33,554,432 pixels. The archive reader caps supported page counts at 4,096, member output at 128 MiB, and total output at 2 GiB. `masks revise` reads inline JSON pixel arrays under the 16 MiB bounded JSON input limit (`BUDGET_EXHAUSTED` for oversized raw JSON plane payloads on large high-resolution pages). These are implementation limits, not measured throughput or process-memory limits.

## GPU evidence

Earlier parity runs on an NVIDIA GeForce RTX 4070 Ti used DX12 (`32.0.16.2124`) and Vulkan (`NVIDIA 621.24`). Both preserved protected samples exactly; editable RGBA8 and RGBA16 samples differed by at most one least-significant bit. The 512 MiB default covers GPU tiles. The CPU's separate 32 MiB strip budget covers scratch only; source pages, masks, color layers, and final output still need memory. [Performance](performance.md) separates buffer accounting from earlier debug timings.

Forced OS driver-reset recovery and non-NVIDIA GPU vendors were not exercised locally. Headless Linux runners with no hardware GPU use the CPU path in `auto`; a software adapter is not GPU parity evidence. Four-target CI builds (`linux-x64`, `linux-arm64`, `windows-x64`, `windows-arm64`) passed on GitHub Actions; see [verification](verification.md).

## Review and retry limits

One host may perform the logical review roles in declared sequential mode. After a repair, it must record a fresh Stage 5a pass for the revised artifacts. Authorized parallel mode uses independent reviewers, one coordinator who alone writes canonical state, and an initial cap of two workers. A repair worker cannot approve their own repair as independent review.

A job allows at most three deliberate attempts. Reconcile an unknown outcome before retrying. Live `A22` tracks local export and source-bound original ingestion separately. A valid offline export leaves `A22` at `pending_live_host`. A host attestation does not authenticate the provider. See [verification](verification.md) for recorded test evidence.

Completed search and repair receipts survive resume. The limits are three searches per character state and three repairs per region. Planning does not spend a repair round. Final export has no `--force` bypass. Use `preview` for unfinished pages; it writes marked PNG directories that do not satisfy the export checks.

## Release and diagnostics

The protected signing workflow binds archives to the release tag's commit. It publishes only Windows and Linux x64 and arm64 packages. The README is English only. CLI run diagnostics show UTC timestamps in the console and project logs.
