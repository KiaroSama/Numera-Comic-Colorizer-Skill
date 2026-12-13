# Architecture overview

Numera Comic Colorizer Skill splits deterministic image processing for manga, manhwa, manhua, and comics from external tool invocation. The Rust workspace prepares inputs, maintains reference and palette memory, enforces protection masks, composites color fields, verifies outputs, and writes final packages. The host agent reads prepared jobs, invokes whichever image or web search tools it has, retrieves original output bytes into the workspace, and writes a normalized result manifest.

## Crate boundaries and acyclic dependencies

| Crate | Sibling dependencies |
| --- | --- |
| `colorizer-ir` | None |
| `colorcore-rs` | None |
| `colorizer-io` | `colorizer-ir`, `colorizer-review`, `colorizer-vision` |
| `colorizer-vision` | `colorizer-ir`, `colorcore-rs` |
| `colorizer-gpu` | `colorcore-rs` |
| `colorizer-host` | `colorizer-ir` |
| `colorizer-review` | `colorizer-ir`, `colorcore-rs`, `colorizer-host` |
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

1. Import hashes originals, decodes canonical RGBA8 or RGBA16 pages, and keeps source order. While holding the import lock, it classifies each decoded page with `colorizer-vision` before publishing a single project revision. Recovery therefore sees the same page classes and color ratios as a completed CLI import. CBZ, CBR, and folder imports read the [supported `ComicInfo.xml` fields](compatibility.md#supported-formats). PDF import resolves direct or inherited `/CropBox`, intersects it with `/MediaBox`, and applies each page's `/UserUnit` to both physical coordinates and rendering. It cross-checks the visible rectangle between `hayro` and `lopdf` and records `PdfTransform.geometry_version = 3`.
2. Reference discovery checks local colored pages first. `references ingest` records a completed external search in `work/references/search-rounds.json` only when the caller passes both `--record-search-round` and `--search-round-id`. Local cover crops and user-locked references do not spend search rounds. Palette, style, and scene decisions remain versioned.
3. Mask building records `P`, `E`, `U`, `A`, and `R`. `MaskSet.auto_p_relpath` tracks untouched automatic protection and its pixels contribute to `mask_sha256`. Use `masks revise` to edit an existing mask. It reads inline arrays or page-sized 8-bit grayscale PNG planes. Relative paths resolve from the override JSON. PNG paths cannot be symlinks. Storing planes separately keeps large pixel arrays out of the 16 MiB JSON manifest. The same protection and reason rules apply to both forms. `masks build` refuses to replace confirmed or manually added protection, even after an edit that only changed labels.
4. In `colorizer-host`, `plan` and `prepare_jobs` resolve the same active references from the locked color bible. The chapter plan uses the largest number of distinct attachments needed by any pending page. Each job uses only its own page's count. With a one-attachment limit, a two-attachment page can put the overall plan on hold while a one-attachment page is ready. The route is `awaiting_host_render` if the count exceeds `HostCapabilities.max_references`, if the limit is absent and the reference set is nonempty, if source-edit support is unknown, or if original retrieval is unconfirmed. Unrelated bank records do not consume reference capacity; a provisional plan before palette lock has zero bound references. Planning holds the workspace lock through publication and preserves the previous plan when active inputs are invalid. Job preparation keeps every bound reference in the `RenderJobRequest`; it never drops references to fit the host. `jobs begin-attempt` checks the current canonical PNG digest under the workspace lock before recording `submission_intent`. Changed, missing, or unreadable canonical bytes leave the attempt budget unchanged. `jobs ingest` checks the canonical file under lock and quarantines a result if the check fails, without replacing accepted artifacts. Host ingestion verification validates each successful attempt using its own capability snapshot in `jobs/<job_id>.attempts.json`. Later changes to `work/host-capabilities.json` do not change that evidence.
5. `jobs prepare --target-size <WIDTHxHEIGHT>` can bind a known host preset in the request. A result can supply an explicit `UniformScalePad` in `RenderJobResult.declared_transform`. Ingestion validates it against the source and the actual output dimensions, then records the accepted declaration on the candidate. The larger scale divided by the smaller must be at most `1.01` to allow pixel rounding. Undeclared mismatches and larger distortions go to quarantine. Composition registers valid proposals to the exact source dimensions before computing linear-light sRGB surface factors via `region_flat` (default) or `smooth_field`. `compose-v2` checks overlapping windows of 32, 64, and 128 pixels to retain local source shading while allowing bounded smooth color variation. The 32 MiB default `ComposeBudget` covers CPU strip scratch only. It does not cap total process memory: inputs, final output, and backend allocations are separate. The GPU tile budget defaults to 512 MiB. Both paths restore exact protected pixels after quantization.
6. QA checks protection, contrast, artifact identity, and the current host provenance of a `smooth_field` layer. Review requires `compose-v2` and records verdicts against the current artifact hashes in `work/review/ledger.json`. `qa check` records a completed repair round in `work/review/<page>.repair-rounds.json` when validating a new post-repair render; planning alone spends no round.
7. Export refuses unreviewed, stale, or failed pages while retaining the project lock through publication. CBZ writes supported chapter metadata and regenerates `PageCount` and `BlackAndWhite=No`. PDF places the approved raster inside the effective visible rectangle in physical points. `qa package` checks CBZ metadata and independently verifies PDF `/MediaBox`, `/CropBox`, `/Rotate`, and raster placement (`cm`). For PDFs saved with `geometry_version < 3`, both paths compare the saved geometry to the retained original. Missing crops or previously unscaled units require reimport followed by masks and review. Explicit export formats are verified using the requested format regardless of filename extension.

## Artifact transactions

Mutating mask, palette, composition, review-acceptance, and repair commands hold one workspace lock from load to commit. `artifacts.intent.json` references streamed rollback copies of the project journal and every mutable destination. A returned error restores that state; the next project load recovers an interrupted transaction before it processes `project.intent.json`. Every backup is verified before restoration starts. Completed writes are flushed before the intent is removed, with directory synchronization where supported.

The lock guard explicitly unlocks on drop, including errors while writing its ownership metadata. A duplicated or temporarily inherited file handle cannot extend the guard's lock ownership. The lock file stays in place so future holders coordinate on the same filesystem object; live competing holders still receive `LockHeld`.

Mask operations additionally track their exact next-revision generated filenames. Failed revisions remove newly created planes and metadata; previously present next-revision orphans are backed up before regeneration. Committed revisions and unrelated filenames remain untouched. Recovery errors preserve the remaining backup data for diagnosis.

## Host render provenance

A `PaletteSheet` provides palette guidance, even when its dimensions happen to equal the source page. It cannot supply a spatial `smooth_field` layer. The compose selector requires a matching spatial artifact role and a full-page job with current source, mask, palette, style, and scene context. `region_flat` remains available without a host image.

New render evidence records `source_render_job_id` and `source_attempt_id` alongside the candidate path and digest. QA, review, and the publication gate validate that exact job and attempt through `colorizer_host::verify_render_ingestion`. Validation includes the successful transition history, original receipt, attempt capability snapshot, prompt route, candidate bytes, canonical source, and every bound reference. Removing the active candidate pointer is harmless when the matching archived receipt remains; conflicting active and archived receipts fail validation.

Legacy schema-1 evidence omits these optional IDs. It remains valid only when persisted receipts identify one unique matching job and attempt. Matching active and archived copies count once; multiple identities require recomposition instead of selecting whichever currently looks valid. Inferred IDs stay in memory and are never added to the legacy evidence, preserving its review-context hash. Optional IDs are omitted when serializing `None`.

If a previously reviewed page fails provenance checks, target it with `repair reopen --project <PATH> --page <ID>`. This clears its current render and review revisions while retaining the source, masks and palette. Compose a new render, check it and record a new review before export.

Scoped palette validation runs before host validation. An unrelated palette edit may advance the global revision while leaving the page's scoped palette digest and layer unchanged; the host check uses that already-validated layer revision. Changes to a bound reference still block publication. Restoring the exact reference bytes restores eligibility without recomposition or rewriting the accepted render evidence. These checks establish persisted host attestation, not authenticated provider identity.

## Installer recovery

Installer recovery validates every present pending or terminal journal before removing files. A matching pending/committed or pending/rolled-back pair represents an interrupted link/unlink transition: recovery retains the terminal decision and removes the redundant pending name before cleanup. Conflicting journals or conflicting terminal decisions fail without deleting their evidence.

Cleanup retains the terminal marker while known staging and backup files are removed. Unexpected files stop cleanup with the marker intact, allowing a later retry after the obstruction is resolved. A markerless transaction directory is removable only when empty, which also recovers interruption between the final marker unlink and directory removal. Directory synchronization is performed where the platform supports it; Windows retains the existing portable filesystem limitations.

## Provider neutrality

The Rust workflow does not call external image or web tools. Run `cargo run --locked -p xtask -- dependency-report` to inspect the dependency graph.

## Release packaging

The [installer](plugin-installation.md) filters a sorted asset inventory by host. Agent Plugins, Claude Code and Muse each have a marketplace index. The two skills and their references share one source tree. The installer maps Hermes entry files and the Copilot manifest to the root of their respective plugins. It verifies each file's digest before committing the transaction. The other layouts retain their relative paths. A skills-only install skips commands and loaders.

Hermes requires a Python registration module. OpenCode V2 loads `index.js` from a package directory, so the entry point uses a type-checked JavaScript module with JSDoc types. The V1 entry point re-exports only the callable plugin. Pi reads the same package's skill paths. These files run in the host. Neither the Rust CLI nor the installer starts an interpreter.

GitHub Actions resolves the release tag to a commit and builds from that SHA. The protected signing job rechecks the tag and verifies each archive's embedded source SHA before signing. Releases cover Windows and Linux on x64 and arm64 only; the project ships no macOS or 32-bit packages. The README is English only. See [verification](verification.md) for release evidence and the [Semgrep workflow pin and refresh procedure](verification.md#github-actions-ci-and-security-workflows).
