# Architecture overview

Numera Comic Colorizer Skill splits deterministic image processing for manga, manhwa, manhua, and comics from external tool invocation. The Rust workspace prepares inputs, maintains reference and palette memory, enforces protection masks, composites color fields, verifies outputs, and writes final packages. The host agent reads prepared jobs, invokes whichever image or web search tools it has, retrieves original output bytes into the workspace, and writes a normalized result manifest.

## PDF rendering and delivery verification

The PDF importer records the original bytes before rasterization. Hayro uses a separate JPEG decoder, so affected image objects and inline operations receive replacement samples in a bounded, in-memory PDF revision. The importer keeps the page transforms, color space, transparency and drawing operations. Unaffected PDFs go to the original renderer unchanged.

The package reader checks the PDF page tree before comparing each leaf to the approved page. Every Flate stream must finish with a valid checksum and consume the exact input. Directory and CBZ checks compare lossless deliveries in blocks against the bytes that the exporter already decoded and checked. The single-image import limit remains 128 MiB. The canonical PNG limit is 512 MiB and the rendered limit is 256 MiB. The full CBZ remains bounded at 512 MiB. A large verified output can exceed the single-image import limit, so retain the original project for future edits.

## Crate boundaries and acyclic dependencies

| Crate | Sibling dependencies |
| --- | --- |
| `colorizer-ir` | None |
| `colorcore-rs` | None |
| `colorizer-io` | `colorizer-ir`, `colorizer-review`, `colorizer-vision` |
| `colorizer-vision` | `colorizer-ir`, `colorcore-rs` |
| `colorizer-gpu` | `colorcore-rs` |
| `colorizer-host` | `colorizer-ir`, `colorizer-vision` |
| `colorizer-review` | `colorizer-ir`, `colorcore-rs`, `colorizer-host`, `colorizer-vision` |
| `colorizer-install` | None |
| `numera-comic-colorizer-cli` | All eight library crates |
| `xtask` | All eight library crates and the `numera-comic-colorizer-cli` library for the A29 replay |

Run maintenance commands with `cargo run --locked -p xtask -- <command>`. The workspace does not require a `.cargo/config.toml` alias.

`colorizer-ir` defines shared contracts such as `Project`, `MaskSet`, `RenderJobRequest`, `RenderJobResult`, `QaReport`, and `ReviewLedger`. Keeping `QaReport` there lets the repair planner use it without depending on `colorizer-review`.

`colorcore-rs` defines the `ComputeKernel` trait and CPU reference implementation. `colorizer-gpu` implements that trait with WGSL compute shaders on DX12 or Vulkan. `colorcore-rs` does not depend on `colorizer-gpu`.

The source reader and host exchange share still-image checks in `colorizer-vision`. Composition reads a bounded candidate once and uses the pixels from the same bytes it hashed. If an attempt receipt is present, it must match the active receipt. A projected guide still requires both. Source review and composition also share the native grayscale mask reader.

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
| `work/batch-generation.json` | Coordinator's latest generation number and SHA-256 of the issued plan |
| `work/parallel/` | Private per-assignment worker staging directories merged only by the single coordinator |

## Preservation and composition data flow

1. Import hashes originals, decodes canonical RGBA8 or RGBA16 pages, and keeps source order. While holding the import lock, it classifies each decoded page with `colorizer-vision` before publishing a single project revision. Recovery therefore sees the same page classes and color ratios as a completed CLI import. CBZ, CBR, and folder imports read the [supported `ComicInfo.xml` fields](compatibility.md#supported-formats). PDF import resolves direct or inherited `/CropBox`, intersects it with `/MediaBox`, and applies each page's `/UserUnit` to both physical coordinates and rendering. It cross-checks the visible rectangle between `hayro` and `lopdf` and records `PdfTransform.geometry_version = 3`.
2. Reference discovery checks local colored pages first. `references ingest` records a completed external search in `work/references/search-rounds.json` only when the caller passes both `--record-search-round` and `--search-round-id`. Local cover crops and user-locked references do not spend search rounds. Palette, style, and scene decisions remain versioned.
3. Mask building records `P`, `E`, `U`, `A`, and `R`. `MaskSet.auto_p_relpath` tracks untouched automatic protection and its pixels contribute to `mask_sha256`. Use `masks revise` to edit an existing mask. It reads inline arrays or page-sized 8-bit grayscale PNG planes. Relative paths resolve from the override JSON. PNG paths cannot be symlinks. Storing planes separately keeps large pixel arrays out of the 16 MiB JSON manifest. The same protection and reason rules apply to both forms. `masks build` refuses to replace confirmed or manually added protection, even after an edit that only changed labels.
4. In `colorizer-host`, `plan` and `prepare_jobs` resolve the same active references from the locked color bible. The chapter plan uses the largest number of distinct attachments needed by any pending page. Each job uses only its own page's count. With a one-attachment limit, a two-attachment page can put the overall plan on hold while a one-attachment page is ready. The route is `awaiting_host_render` if the count exceeds `HostCapabilities.max_references`, if the limit is absent and the reference set is nonempty, if source-edit support is unknown, or if original retrieval is unconfirmed. Unrelated bank records do not consume reference capacity; a provisional plan before palette lock has zero bound references. Planning holds the workspace lock through publication and preserves the previous plan when active inputs are invalid. Job preparation keeps every bound reference in the `RenderJobRequest`; it never drops references to fit the host. `jobs begin-attempt` checks the current canonical PNG digest under the workspace lock before recording `submission_intent`. Changed, missing, or unreadable canonical bytes leave the attempt budget unchanged. `jobs ingest` checks the canonical file under lock and quarantines a result if the check fails, without replacing accepted artifacts. Host ingestion verification validates each successful attempt using its own capability snapshot in `jobs/<job_id>.attempts.json`. Later changes to `work/host-capabilities.json` do not change that evidence.
5. `jobs prepare --target-size <WIDTHxHEIGHT>` can bind a known host preset in the request. A result can supply an explicit `UniformScalePad` in `RenderJobResult.declared_transform`. Ingestion validates it against the source and the actual output dimensions, then records the accepted declaration on the candidate. The larger scale divided by the smaller must be at most `1.01` to allow pixel rounding. Undeclared mismatches and larger distortions go to quarantine. Composition registers valid proposals to the exact source dimensions before computing linear-light sRGB surface factors via `region_flat` (default) or `smooth_field`. `compose-v2` checks overlapping windows of 32, 64, and 128 pixels to retain local source shading while allowing bounded smooth color variation. With `--chroma-only`, the renderer removes the brightness component of the host correction in linear RGB. It scales the remaining correction to stay in gamut and within 12% of each approved channel factor. The CLI reserves page buffers first, then assigns up to 32 MiB to CPU strips and the remaining allowance to GPU tiles within a shared 512 MiB default. See [buffer accounting](performance.md). Both paths restore exact protected pixels after quantization.
6. QA checks protection, contrast, artifact identity, and the current host provenance of a `smooth_field` layer. Review requires `compose-v2` and records verdicts against the current artifact hashes in `work/review/ledger.json`. The first completed `qa check` or `qa review-pack` for a new post-repair render records the round in `work/review/<page>.repair-rounds.json`. A plan alone spends no round.
7. Export refuses unreviewed, stale, or failed pages while retaining the project lock through publication. CBZ writes supported chapter metadata and regenerates `PageCount` and `BlackAndWhite=No`. PDF places the approved raster inside the effective visible rectangle in physical points. `qa package` checks CBZ metadata and independently verifies PDF `/MediaBox`, `/CropBox`, `/Rotate`, and raster placement (`cm`). For PDFs saved with `geometry_version < 3`, both paths compare the saved geometry to the retained original. Missing crops or previously unscaled units require reimport followed by masks and review. Explicit export formats are verified using the requested format regardless of filename extension.

## Work admission and recovery

New project IDs bind the ordered original and canonical page digests and the page count. Opening an older project preserves its ID. For CBZ and CBR, the manifest verifies extracted originals. Keeping the source archive does not independently authenticate every container byte or sidecar.

The importer and recovery checks allow 128 MiB per original image and 512 MiB per chapter PDF. Canonical PNGs and reference crops can reach 512 MiB because re-encoding 16-bit samples can expand the file. Native mask planes and rendered PNGs use a 256 MiB limit. The verifier checks file size before hashing and caps the stream in case the file grows. Each review comparison must also match the length and hash of the image rebuilt from the approved inputs.

For a fresh host submission, `status`, `resume` and `jobs begin-attempt` apply the same checks to the saved request. A locked workspace needs the current palette, style and scene even if a request has no reference attachments. When a page has masks, both spatial and palette-only jobs check every plane, label count, coverage figure and region bound against the manifest and the two region files. Chapter requests must cover the full source grid before submission, composition and publication. A declared output scale or padding can still change the output size. Each resolved row needs its reviewed RGB. Only spatial jobs send targets. Admission recomputes the prompt and region mappings before spending an attempt. Restore a missing input before retrying. An already submitted attempt keeps its identity throughout reconciliation. A late reply cannot reopen a reviewed page.

An unchanged colored page has no color layer or rendered revision. After `qa verify-review` validates its original-source review, the project records `review_rev: 0` and recovery includes it in `accepted_pages`. Import alone never marks a page accepted. The CLI checks each recorded approval against the on-disk evidence. A missing or stale receipt moves the affected page into `unaccepted_pages` with a reason in `blocked_review_reasons`. It leaves the project and submission queue untouched. `repair reopen` clears this progress marker, and final export still verifies the current QA, review ledger and original bytes. For projects reviewed by older versions, run `qa verify-review` once with the existing valid ledger to record this state without rendering again.

The coordinator issues `parallel/plan.json` and `batch-generation.json` in one transaction. Restoring a previous `parallel/` directory cannot revive old receipts. Merge reconstructs the partition in source order, checks live dependencies, then compares each receipt with its assignment, including any worker ID specified at issue time. A failure leaves `parallel/merged.json` unchanged.

## Artifact transactions

The coordinator can accept specific worker output with `compose --adopt handoff.json`. The recorded plan, accepted merge, current project, authorized worker, page and rendered file digest must agree. A mismatch rolls back the composition. The saved render evidence records the contributor alongside the digest and revision. The independent reviewer must be a different person or agent. An assignment without adoption leaves review eligibility unchanged.

The CLI writes each new batch plan, merge result and generation record to a unique temporary file in the destination directory. It flushes the file before replacing the destination. A retry can proceed even if the operating system reuses a process ID and an old temporary file still exists.

Batch planning and changes to masks, palettes, renders, QA reports, review packs, reviews and repair counters hold one workspace lock from load to commit. `artifacts.intent.json` references streamed rollback copies of the project journal and every mutable destination. A returned error restores that state; the next project load recovers an interrupted transaction before it processes `project.intent.json`. Every backup is verified before restoration starts. Completed writes are flushed before the intent is removed, with directory synchronization where supported.

The lock guard explicitly unlocks on drop, including errors while writing its ownership metadata. A duplicated or temporarily inherited file handle cannot extend the guard's lock ownership. The lock file stays in place so future holders coordinate on the same filesystem object; live competing holders still receive `LockHeld`.

Mask operations additionally track their exact next-revision generated filenames. Failed revisions remove newly created planes and metadata; previously present next-revision orphans are backed up before regeneration. Committed revisions and unrelated filenames remain untouched. Recovery errors preserve the remaining backup data for diagnosis.

## Host render provenance

The library checks the persisted `color-bible.json` before publishing named workspace bindings. The caller-supplied palette must match the locked revision and content. Anonymous RGB values can be revalidated directly from reviewed masks. Standalone anchors can use an in-memory palette. An approved named swatch may itself be called `manual-rgb`.

A `PaletteSheet` provides palette guidance, even when its dimensions happen to equal the source page. It cannot supply a spatial `smooth_field` layer. The compose selector requires a matching spatial artifact role and a full-page job with current source, mask, palette, style, and scene context. For a named region, compare its RGB, character, state and swatch with the approved row. A corrected row rules out an older result with a conflicting color. Prefer a fully mapped, verified result over a compatible older result that lacks targets. If verification fails for one result, inspect its peers and then any compatible older result. Keep the verification error if none succeeds. When two results have equal priority, `compose --job` selects the reviewed request for that page without editing the attempt history. `region_flat` remains available without a host image.

New render evidence records `source_render_job_id` and `source_attempt_id` alongside the candidate path and digest. QA, review, and the publication gate validate that exact job and attempt through `colorizer_host::verify_render_ingestion`. Validation includes the successful transition history, original receipt, attempt capability snapshot, prompt route, candidate bytes, canonical source, and every bound reference. Fresh composition needs the active candidate. A projected guide also needs the archived receipt for that attempt. Once a render exists, the matching archive can prove its origin even if the active pointer is gone. When both receipts exist they must agree. Each result must have one original for its expected role. Verification decodes the same bytes it hashed and checks the attempt's transitions before accepting a result. Recovery reuses verified pixels within the current page check and opens a fresh snapshot on the next command.

Legacy schema-1 evidence omits these optional IDs. It remains valid only when persisted receipts identify one unique matching job and attempt. Matching active and archived copies count once; multiple identities require recomposition instead of selecting whichever currently looks valid. Inferred IDs stay in memory and are never added to the legacy evidence, preserving its review-context hash. Optional IDs are omitted when serializing `None`.

If a previously reviewed page fails provenance checks, target it with `repair reopen --project <PATH> --page <ID>`. This clears its current render and review revisions while retaining the source, masks and palette. Compose a new render, check it and record a new review before export.

Scoped palette validation runs before host validation. An unrelated palette edit may advance the global revision while leaving the page's scoped palette digest and layer unchanged; the host check uses that already-validated layer revision. Changes to a bound reference still block publication. Restoring the exact reference bytes restores eligibility without recomposition or rewriting the accepted render evidence. These checks establish persisted host attestation, not authenticated provider identity.

## Installer recovery

The installer prepares a private directory before it publishes the transaction. If the process stops before that first rename, a `.numera-install-*` directory may remain with a draft journal. No installed file has moved at that point. A retry uses a new directory and leaves the unclaimed one alone.

Installer recovery validates every present pending or terminal journal before removing files. Pending and terminal markers may coexist only when both names identify the same file. The terminal decision then controls recovery. Separate files with identical bytes are ambiguous. Conflicting journals or conflicting terminal decisions fail without deleting their evidence.

Recovery checks every staged link, destination and backup before it removes anything. Cleanup retains the terminal marker while known staging and backup files are removed. Unexpected files stop cleanup with the marker intact, allowing a later retry after the obstruction is resolved. A markerless transaction directory is removable only when empty, which also recovers interruption between the final marker unlink and directory removal. Directory synchronization is performed where the platform supports it; Windows retains the existing portable filesystem limitations.

## Provider neutrality

The Rust workflow does not call external image or web tools. Run `cargo run --locked -p xtask -- dependency-report` to inspect the dependency graph.

## Release packaging

The [installer](plugin-installation.md) filters a sorted asset inventory by host. Agent Plugins, Claude Code, Cursor and Muse each have a marketplace index. The Muse installer places its catalog at `.claude-plugin/marketplace.json` for discovery and keeps the native descriptor under `.muse-plugin/`. The six bundled skills (two colorizer workflow skills and four native editorial writing guides) and their references share one source tree. The installer maps Hermes entry files and the Copilot manifest to the root of their respective plugins. It verifies each file's digest before committing the transaction. Project and direct installs strip the outer `skills/` directory. The `skills-only` format keeps that directory. All three omit commands and loaders.

Hermes requires a Python registration module. OpenCode V2 can read a workspace configuration or load `index.js` from a package directory. The optional entry point uses a type-checked JavaScript module with JSDoc types. The V1 entry point re-exports only the callable plugin. Pi reads the same package's skill paths. These files run in the host. Neither the Rust CLI nor the installer starts an interpreter.

GitHub Actions resolves the release tag to a commit and reuses the four binaries from CI on that SHA. The protected signing job rechecks the tag and verifies each archive's embedded source SHA before signing. Four ZIPs target Windows and Linux on x64 and arm64. Two more carry plugins without a binary. The Antigravity archive isolates its root manifest from the other loaders. The README is English only. See [verification](verification.md) for release evidence and the [Semgrep workflow pin and refresh procedure](verification.md#github-actions-ci-and-security-workflows).
