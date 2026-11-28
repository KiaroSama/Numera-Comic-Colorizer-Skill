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

1. Import hashes original bytes, decodes pages into canonical RGBA8 or RGBA16 working buffers, and records source page order, reading direction, and color classification. It holds an OS file lock while staging the import and recovers interrupted staging on the next import.
2. Reference discovery inspects supplied colored pages first, emits bounded host search briefs when needed, and locks a versioned `ColorBible`, `StyleLock`, and `SceneContext`.
3. Mask building marks protected regions in `P`, uncertain regions in `U`, and editable art in `E`, with `A = 0` everywhere in `P`, `U`, or outside `E`. Inspect overlays and revise any missed protection or overbroad exclusions before composing.
4. Job preparation writes `RenderJobRequest` manifests tailored to `HostCapabilities`. Before calling an external image tool, `jobs begin-attempt` records a `submission_intent` event inside the workspace lock.
5. Result ingestion checks local files, recomputes hashes and dimensions independently, rejects previews or mismatched artifacts into quarantine, and transitions status-only events without pretending an image arrived.
6. Composition computes linear-light sRGB surface factors via `region_flat` (default) or `smooth_field`, which removes duplicated source tone before applying `O = S * F`. The default 512 MiB budget covers GPU dispatch tiles. Image loading and composition still allocate full-page arrays in host RAM. For RGBA8, the composition buffers alone use about 52 bytes per pixel, excluding the original image, masks, color layer, and allocator or driver overhead. Both backends copy protected pixels from the canonical original buffer after quantization.
7. Machine QA checks zero changed protected pixels, chromatic contours at unchanged luminance, ink contrast, and artifact hashes. Visual review packs feed Stage 5a, whose verdicts bind to current artifact SHA-256 digests in `review/ledger.json`.
8. Final export refuses unreviewed, stale, or failed pages and verifies reopened PNG folders, CBZ archives, and Flate-compressed raster PDFs against approved page buffers.

## Provider neutrality

The Rust workflow does not call external image or web tools. Run `cargo run --locked -p xtask -- dependency-report` to inspect the dependency graph.

## Release packaging

GitHub Actions resolves the release tag to a commit and builds from that SHA. The protected signing job rechecks the tag and verifies each archive's embedded source SHA before signing. Releases cover Windows and Linux on x64 and arm64 only; the project ships no macOS or 32-bit packages. The README is English only. See [verification](verification.md) for release evidence.
