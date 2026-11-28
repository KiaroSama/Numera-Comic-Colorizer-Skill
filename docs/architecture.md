# Architecture overview

Numera Comic Colorizer Skill splits deterministic image processing for manga, manhwa, manhua, and comics from external tool invocation. The Rust workspace prepares inputs, maintains reference and palette memory, enforces protection masks, composites color fields, verifies outputs, and writes final packages. The host agent reads prepared jobs, invokes whichever image or web search tools it has, retrieves original output bytes into the workspace, and writes a normalized result manifest.

## Crate boundaries and acyclic dependencies

| Crate | Sibling dependencies |
| --- | --- |
| `colorizer-ir` | None |
| `colorcore-rs` | None |
| `colorizer-io` | `colorizer-ir` |
| `colorizer-vision` | `colorizer-ir`, `colorcore-rs` |
| `colorizer-gpu` | `colorcore-rs` |
| `colorizer-host` | `colorizer-ir` |
| `colorizer-review` | `colorizer-ir`, `colorcore-rs` |
| `colorizer-install` | None |
| `numera-comic-colorizer-cli` | All eight library crates |
| `xtask` | All eight library crates |

Run maintenance commands with `cargo run --locked -p xtask -- <command>`. The workspace does not require a `.cargo/config.toml` alias.

`colorizer-ir` defines shared contracts such as `Project`, `MaskSet`, `RenderJobRequest`, `RenderJobResult`, `QaReport`, and `ReviewLedger`. Keeping `QaReport` there lets the repair planner use it without depending on `colorizer-review`.

`colorcore-rs` defines the `ComputeKernel` trait and CPU reference implementation. `colorizer-gpu` implements that trait with WGSL compute shaders on DX12 or Vulkan. `colorcore-rs` does not depend on `colorizer-gpu`.

## Workspace directory layout

`import --out <project-base>` creates `<project-base>/work/`. Each project stores `project.json` there. Artifact paths are relative to `work/`, use forward slashes, and reject traversal:

| Directory | Contents |
| --- | --- |
| `work/originals/` | Byte-identical copies of imported input files |
| `work/source/` | Canonical decoded working pages with recorded orientation, bit depth, and transforms |
| `work/references/` | Staged local colored crops and verified external references with SHA-256 provenance |
| `work/masks/` | Source-coordinate protection (`P`), editable (`E`), uncertain (`U`), alpha (`A`), and region (`R`) masks |
| `work/regions/<page>.json` | Census of current semantic region IDs for the page |
| `work/jobs/` | Immutable render job requests, prompt packs, and persisted attempt intents |
| `work/candidates/` | Untrusted local artifacts retrieved by the host before validation |
| `work/layers/` | Approved linear-light sRGB color layers kept separate from source pages |
| `work/rendered/` | Final composited pages after canonical protected-pixel restoration |
| `work/review/` | Full-page views, zoom crops, difference maps, contact sheets, and `ledger.json` |
| `work/logs/` | Four-level redacted UTC logs in JSONL and plain text |
| `work/parallel/` | Private per-assignment worker staging directories merged only by the single coordinator |

## Preservation and composition data flow

1. Import hashes originals, decodes canonical RGBA8 or RGBA16 pages, and keeps source order. It holds an OS file lock while staging. CBZ, CBR, and folder imports read `ComicInfo.xml` when present. `<Manga>YesAndRightToLeft</Manga>` sets right-to-left unless `--reading-direction` overrides it. PDF import resolves direct or inherited `/CropBox`, intersects it with `/MediaBox`, and cross-checks the visible rectangle between `hayro` and `lopdf` before storing `PdfTransform.crop_box`.
2. Reference discovery checks local colored pages first. `references ingest` records completed external search rounds in `work/references/search-rounds.json`. Palette, style, and scene decisions remain versioned.
3. Mask building records `P`, `E`, `U`, `A`, and `R`. `MaskSet.auto_p_relpath` tracks untouched automatic protection and its pixels contribute to `mask_sha256`. An unreviewed revision can correct a false positive with an explicit reason while preserving other automatic pixels and semantic labels. Reviewed or manually added protection remains locked.
4. Job preparation writes `RenderJobRequest` manifests for the recorded `HostCapabilities`. `jobs begin-attempt` checks the current canonical PNG digest under the workspace lock before recording `submission_intent`. Changed, missing, or unreadable canonical bytes leave the attempt budget unchanged. `jobs ingest` also checks the canonical file under lock and quarantines a result if the check fails, without replacing accepted artifacts.
5. Composition computes linear-light sRGB surface factors via `region_flat` (default) or `smooth_field`. `compose-v2` checks overlapping windows of 32, 64, and 128 pixels to retain local source shading while allowing bounded smooth color variation. The CPU compositor uses horizontal strips with a 32 MiB default `ComposeBudget` for scratch; loaded inputs and final output are separate. The GPU tile budget defaults to 512 MiB. Both paths restore exact protected pixels after quantization.
6. QA checks protection, contrast, and artifact identity. Review requires `compose-v2` and records verdicts against the current artifact hashes in `work/review/ledger.json`. `qa check` records a completed repair round in `work/review/<page>.repair-rounds.json` when validating a new post-repair render; planning alone spends no round.
7. Export refuses unreviewed, stale, or failed pages. CBZ writes chapter metadata with `<BlackAndWhite>No</BlackAndWhite>` and the actual `<PageCount>`. PDF places the approved raster inside the effective visible rectangle without stretching it across the media box. `qa package` independently checks CBZ metadata and verifies PDF `/MediaBox`, `/CropBox`, `/Rotate`, and raster placement (`cm`).

## Provider neutrality

The Rust workflow does not call external image or web tools. Run `cargo run --locked -p xtask -- dependency-report` to inspect the dependency graph.

## Release packaging

GitHub Actions resolves the release tag to a commit and builds from that SHA. The protected signing job rechecks the tag and verifies each archive's embedded source SHA before signing. Releases cover Windows and Linux on x64 and arm64 only; the project ships no macOS or 32-bit packages. The README is English only. See [verification](verification.md) for release evidence.
