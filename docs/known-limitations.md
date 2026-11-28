# Known limitations

## External tools and local inputs

The Rust CLI works with local files. Image generation, source editing, and web reference searches belong to the host agent. The CLI does not call providers or download their results. A host must retrieve original files and place them under the local workspace. A preview, thumbnail, or remote URL is not an original artifact. The fixture exchange does not establish compatibility with a live provider.

## Protection and reading order

The geometric protection checks have synthetic test coverage. Handwritten manga SFX, signatures, watermarks, and unusual layouts need visual inspection; the mask can miss them or cover editable art. Inspect the overlays, revise the mask with `masks revise --project <path> --page <id> --override <file>` where needed, then run QA and review again.

`colorizer-io` accepts `reading_direction` in `ImportOptions` as a reserved option. Import keeps source order and preserves spreads as single pages. The field is not persisted in `project.json` and does not reorder pages.

## Delivery compression

`export` defaults to `--quality lossless`. It writes a lossless PNG folder, CBZ, or Flate-compressed raster PDF. The optional JPEG levels are `very-low` (50), `low` (68), `medium` (82), and `high` (92). They use pure Rust JPEG encoding only for delivery: `.jpg` pages in folders or CBZ, and `DCTDecode` raster streams in PDF. Export leaves originals and approved working renders untouched.

Use `lossless` when the recipient needs exact decoded pixels. `qa package` detects the encoding and reports `lossless_verified: true` only after verifying exact pixel equality. For JPEG delivery it checks page count, natural order, exact dimensions, valid decoding, and bounded RGB fidelity, and reports `lossless_verified: false`.

## Archives and allocation limits

Malformed CBR rejection, real RAR4 store archives, and WinRAR 7.23 RAR5 archives all have byte-exact integration tests using the pure Rust `rars` library; no external `unrar` executable is called. Unusual legacy RAR compression filters, encrypted headers, and multi-volume split archives were not tested.

The importer caps decoded images at 33,554,432 pixels. The archive reader caps supported page counts at 4,096, member output at 128 MiB, and total output at 2 GiB. `masks revise` reads inline JSON pixel arrays under the 16 MiB bounded JSON input limit (`BUDGET_EXHAUSTED` for oversized raw JSON plane payloads on large high-resolution pages). These are implementation limits, not measured throughput or process-memory limits.

## GPU evidence

The local parity suite ran on an NVIDIA GeForce RTX 4070 Ti on both DX12 (`32.0.16.2124`) and Vulkan (`NVIDIA 621.24`). Both backends preserved protected samples exactly; editable RGBA8 and RGBA16 samples differed by at most one least-significant bit. The default GPU tile budget is 512 MiB. Benchmark timings in [performance](performance.md) use the debug profile.

Forced OS driver-reset recovery and non-NVIDIA GPU vendors were not exercised locally. Headless Linux runners with no hardware GPU use the CPU path in `auto`; a software adapter is not GPU parity evidence. Four-target CI builds (`linux-x64`, `linux-arm64`, `windows-x64`, `windows-arm64`) passed on GitHub Actions; see [verification](verification.md).

## Review and retry limits

One host may perform the logical review roles in declared sequential mode. After a repair, it must record a fresh Stage 5a pass for the revised artifacts. Authorized parallel mode uses independent reviewers, one coordinator who alone writes canonical state, and an initial cap of two workers. A repair worker cannot approve their own repair as independent review.

A job allows at most three deliberate image attempts. An unknown outcome must be reconciled before another attempt can start. The repair limit is three rounds per region. Final export has no `--force` bypass. Use `preview` for unfinished pages; it writes marked PNG directories only, rejects CBZ or PDF preview requests, and does not satisfy the export checks.
