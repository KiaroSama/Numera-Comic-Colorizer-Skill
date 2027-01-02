# Numera Comic Colorizer Skill specification

Numera Comic Colorizer Skill (`numera-comic-colorizer` / `numera-comic-colorizer.exe`) is a pure Rust colorization toolkit for manga, manhwa, manhua, and comics. The [host installation guide](plugin-installation.md) covers the two shared skills, host manifests and marketplace indexes.

- Repository: `https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill`
- License: `GPL-3.0-or-later`
- Toolchain: Rust `1.101.0`, edition `2024`, workspace resolver `3`
- Release targets: Windows x64 (`x86_64-pc-windows-msvc`), Windows arm64 (`aarch64-pc-windows-msvc`), Linux x64 (`x86_64-unknown-linux-gnu`), and Linux arm64 (`aarch64-unknown-linux-gnu`). macOS and 32-bit targets are excluded.
- Branding: `assets/Logo.png` is the official artwork. Windows MSVC builds embed a native executable icon, and other targets retain the embedded PNG bytes.
- Upstream baseline: selective adaptation from `KiaroSama/Revayat-Comic-Skill` inspected through `e0da500fb0d4aba1c3a38e8ec2dc658ce8443941` (`v2.0.6`, compared against `8aa9809b156223e18c2b3dc858ce1b809fb766d2`).

## Core requirements (R01 to R16)

| ID | Requirement | Primary crates and assets |
| --- | --- | --- |
| R01 | Keep Python, Node.js, OpenCV, local diffusion and C codecs out of the Rust CLI and installer. Hermes and OpenCode load their own registration modules | Workspace root, `xtask` |
| R02 | Selective Revayat Rust module reuse with recorded provenance and retained attribution | `docs/upstream-provenance.md`, `LICENSE` |
| R03 | Eighteen installation formats share the six bundled skills (two colorizer workflows plus four native editorial writing guides), with separate project and direct directory options | Thirteen manifests, four marketplace indexes, `install/skill-files.txt` and the [host guide](plugin-installation.md) |
| R04 | Six-stage, seven-role logical workflow (1, 2, 3, 4, 5a, 5b, 6) and default worker policy | `skills/numera-comic-colorizer/references/`, `colorizer-ir` |
| R05 | Detect and prioritize user locks and local colored pages or covers before external search | `colorizer-io`, `colorizer-vision`, `colorizer-ir` |
| R06 | Bounded external anime and web reference ingestion with source provenance and conflict tracking | `colorizer-ir`, `references/reference-research.md` |
| R07 | Character, state, outfit, material, palette, style, and scoped lighting continuity | `colorizer-ir`, `colorizer-review` |
| R08 | Preserve source artwork so model RGB acts only as a bounded color proposal | `colorcore-rs`, `colorizer-vision`, `colorizer-review` |
| R09 | Preserve all channels in protected (`P`), uncertain (`U`), unauthorized (`!E`) and zero-coverage (`A=0`) pixels. Preserve source alpha everywhere | `colorizer-vision`, `colorcore-rs`, `colorizer-review` |
| R10 | Zero required provider, server, model ID, API key, HTTP or TLS client, or MCP client in Rust core | `colorizer-host`, `deny.toml`, `xtask` |
| R11 | Single provider-neutral local job, attempt, and result exchange contract for native, MCP, or fixture tools | `colorizer-host`, `schemas/`, `examples/host-exchange/` |
| R12 | Safe PNG, JPEG, WebP, TIFF, CBZ, CBR, and PDF import. Verified lossless export by default, with optional JPEG encoding for delivery only | `colorizer-io`, CLI |
| R13 | Optional `wgpu` compute (`--device auto\|gpu\|cpu`, 512 MiB managed buffer budget) with CPU fallback in auto mode | `colorcore-rs`, `colorizer-gpu` |
| R14 | Atomic journaled state, resumable jobs, stale-work rejection, and bounded retries or repairs (3 and 3) | `colorizer-ir`, `colorizer-host`, `colorizer-review` |
| R15 | Four-level redacted UTC logs (`DEBUG`, `INFO`, `WARNING`, `ERROR`), English documentation, and PowerShell 7 examples | `colorizer-ir`, CLI, `README.md`, `docs/` |
| R16 | Artifact-bound `review/ledger.json`, machine QA hard gates (15 defect codes), and real visual review | `colorizer-review`, `xtask` |

## Acyclic workspace dependencies

| Crate | Responsibility |
| --- | --- |
| `colorizer-ir` | Shared contracts and durable state |
| `colorcore-rs` | Linear-light composition and CPU reference |
| `colorizer-io` | Comic import and export |
| `colorizer-vision` | Page classification, reference crops, masks, and correspondence checks |
| `colorizer-gpu` | Tiled `wgpu` compute and CPU selection |
| `colorizer-host` | Local job requests, attempt tracking, and result ingestion |
| `colorizer-review` | QA, review packs, and export checks |
| `colorizer-install` | Transactional installer |
| `numera-comic-colorizer-cli` | Command-line interface and orchestration |
| `xtask` | Maintenance and verification commands |

See [architecture](architecture.md#crate-boundaries-and-acyclic-dependencies) for each crate's dependencies.

## Non-negotiable preservation invariant

Each colorized page must match the canonical source's exact pixel dimensions (`width x height`). Do not resize or crop the page or distort its aspect ratio. Apply color only; leave source line art, textures, screentones, hatching, and object shapes untouched. Never redraw or restyle the source. Register any host proposal to source coordinates before composition; do not transform the source to fit a proposal.

For every canonical source pixel `x`:

```text
if P[x] || U[x] || !E[x] {
    output[x] = original_canonical_pixel[x];
} else {
    output[x] = source_driven_color_composite(source[x], color_field[x], A[x]);
}
```

Final protected-pixel restoration runs in canonical encoded representation after all color math, GPU compute, filtering, or quantization. The invariant applies to `work/rendered/` and to decoded lossless deliveries. JPEG deliveries may change decoded samples; they never replace the approved working pages or the files under `work/originals/`.

## Revision and delivery contracts

- Composition and review use `compose-v2`. Overlapping 32-, 64-, and 128-pixel windows retain local source shading while allowing bounded smooth variation. CPU strips use up to 32 MiB within the shared composition budget. Guide projection has its own managed buffer budget. Both commands default to 512 MiB.
- Each new mask revision binds `auto_p_relpath` into `mask_sha256`. A semantic edit or justified correction preserves the untouched automatic protection still in `P`. Manual or reviewed protection cannot be removed, and `masks build` refuses atomically before any write if any selected page has confirmed or manual protection (`masks revise` is used instead). Accepted revisions invalidate dependent color, render, and review state.
- PDF import cross-checks `hayro` and `lopdf` on the effective visible rectangle from direct or inherited `/CropBox` intersected with `/MediaBox`. Each page's positive, finite `/UserUnit` scales both rasterization and physical coordinates. `PdfTransform.crop_box` stores the crop in physical PDF points and `PdfTransform.geometry_version` records version `3`. Export places the raster in that normalized rectangle, and `qa package` checks `/MediaBox`, `/CropBox`, `/Rotate`, and placement (`cm`) independently. Legacy saves with `geometry_version < 3` are checked against the retained original PDF: matching media box, rotation, and crop continue working, including ordinary version-2 pages. Missing crops or previously unscaled nondefault units fail explicitly and ask for reimport.
- `jobs begin-attempt` and `jobs ingest` hash the current canonical PNG on disk under the workspace lock. A missing, unreadable, or changed source costs no attempt and causes ingestion to quarantine the result without replacing accepted work.
- `masks revise --override <file>` accepts inline arrays or `p_png`, `e_png`, `u_png`, `a_png`, and `r_png` paths relative to the override JSON. PNG planes must be non-symlink 8-bit grayscale files at the exact page dimensions. Both representations enforce the same protection and reason rules. The JSON manifest remains limited to 16 MiB.
- `jobs prepare --target-size <WIDTHxHEIGHT>` can declare a fixed host preset. An optional `RenderJobResult.declared_transform` records an explicit `UniformScalePad` for the returned original. The larger scale divided by the smaller must be at most `1.01`. Ingestion quarantines undeclared size mismatches or invalid mappings. Composition registers validated candidates to `(page.width, page.height)` and leaves the source unchanged.
- In a locked workspace, starting an attempt requires the current palette, style, scene and, for a spatial proposal, valid mask and region files. Review blocks new attempts until an explicit reopen. Reconcile outstanding attempts even on a reviewed page.
- Job-bound reference images are rehashed at attempt creation, ingestion, candidate selection, and evidence verification. A changed or missing reference cannot consume an attempt or validate a result. Partial output remains recorded but cannot be composed until the same attempt succeeds.
- For a smooth field, an explicit `--job` chooses among verified results at the highest available coverage. Allow one choice per pending page. A tie without a choice, an unknown ID or an unused selection leaves the previous render intact. Never alter the host history to resolve a tie.
- Mask, palette, composition, review acceptance, and repair commands retain the workspace lock through project publication. Their mutable artifacts have a rollback intent: ordinary failure restores the prior accepted state, and project loading recovers an interrupted transaction before reading the project journal. Generated next-revision mask files are included in recovery, so a corrected retry can use a different explanation. Successful publication flushes files and supported directory metadata before removing the intent. Export retains the lock from its gate through verified publication.
- CBZ, CBR, and folder imports carry `ComicInfo.xml` chapter metadata across 10 supported fields (`Title`, `Series`, `Number`, `Volume`, `Summary`, `Writer`, `Penciller`, `Colorist`, `LanguageISO`, and `Manga`); unsupported fields (such as `Publisher`) and XML comments are not preserved. `<Manga>YesAndRightToLeft</Manga>` selects right-to-left if `--reading-direction <ltr|rtl>` is absent. CBZ export writes `<BlackAndWhite>No</BlackAndWhite>` and the delivered `<PageCount>`; `qa package` verifies the metadata.
- Completed external searches and repairs count toward separate three-round limits. Ordinary `references ingest` calls without `--record-search-round` (such as local cover crops and user-locked references) spend zero search rounds and stay ingestible even after three external searches finish. `references ingest --record-search-round <CHARACTER[:STATE]> --search-round-id <ID>` records a completed external search in `work/references/search-rounds.json` (multiple files ingested under the same round ID count as one round; reusing an ID across different targets fails). `qa check` binds a completed repair to the new render in `work/review/<page>.repair-rounds.json`. `qa repair` and `repair plan` alone spend no round. Resume keeps both histories.

## Export quality

`export --quality` accepts `very-low` (JPEG 50), `low` (JPEG 68), `medium` (JPEG 82), `high` (JPEG 92), and `lossless` (default). Lossless delivery uses PNG folders, CBZ, or Flate-compressed raster PDF. For the four JPEG levels, the pure Rust encoder writes `.jpg` pages in folders and CBZ or `DCTDecode` raster streams in PDF. `preview` has no quality option and writes a lossless PNG folder.

The separate `private-proof` command requires current human cast approval, writes an unfinished label on each page, and refuses existing destinations. The proof has an independent digest and cannot satisfy final package checks. `storage-report` and `estimate` provide read-only resource checks without creating renders, spending attempts or recording approval.

`qa package` detects the encoding and reopens the delivery. It checks exact pixel equality for lossless exports and reports `lossless_verified: true`. For JPEG exports it checks page count, natural order, exact dimensions, valid decoding, and bounded RGB fidelity, and reports `lossless_verified: false`.

## Acceptance matrix

Run the offline cases with `cargo run --locked -p xtask -- evaluate --offline`. For live evidence, use `cargo run --locked -p xtask -- evaluate --live-results <manifest>`. See [verification](verification.md) for recorded results.

Live evaluation reports `local_export` separately from `host_ingestion`. Host ingestion validates the current job, the persisted prompt route, each successful attempt's own immutable `capabilities` snapshot in `jobs/<job_id>.attempts.json` (not mutable workspace-global `work/host-capabilities.json`), `is_original: true`, `ResultOutcome::Succeeded`, and exact hashes tying the original to the source and approved render. It reports `provider_attribution: host_attested_not_authenticated` when that evidence passes. A valid local export with no host jobs leaves `A22` at `pending_live_host`.

| Case | Scenario | Required result |
| --- | --- | --- |
| A01 | Colored cover and opening pages before a monochrome chapter | Extract local references first and leave original files unchanged. |
| A02 | Spot color on an otherwise monochrome page | Keep existing color and plan the remaining art separately. |
| A03 | Stylized cover conflicts with neutral official art | Flag the conflict and leave the palette unchanged until review resolves it. |
| A04 | Anime adaptation changes an outfit or hair color | Scope the evidence to the character, state, and adaptation. Leave priority to review. |
| A05 | Similar characters, extreme poses, or tiny accessories | Bind regions to explicit identities and leave uncertain regions unresolved. |
| A06 | Character changes outfit, form, or age | Create a separate state palette and retain the previous state. |
| A07 | Night scene, flashback, or colored lighting | Scope the lighting override to the scene and keep the base palette. |
| A08 | Only a search thumbnail is available | Do not use the thumbnail as verified original evidence. |
| A09 | Bounded search finds no reliable reference | Mark the reference provisional or unresolved. Do not invent an official color. |
| A10 | Light, dark, colored, empty, open, or tailed balloon | Preserve every protected sample in the balloon. |
| A11 | Vertical Japanese, Persian, Latin, handwriting, or SFX | Keep text intact without recoloring, erasing, translating, or retypesetting it. |
| A12 | Number badge, signature, watermark, credits, or gutter | Preserve protected samples exactly in the approved render and in the decoded lossless export. |
| A13 | Anti-aliased art or protected text and balloon edges | Keep protected samples exact and use source coverage on editable art without adding fringes. |
| A14 | White artwork interior | Apply the approved visible color without forcing the original luminance globally. |
| A15 | Solid black hair or clothing | Keep the source ink without adding highlights. |
| A16 | Hatching, screentones, speed lines, or faint scanned detail | Keep exact source pixel dimensions and preserve geometry and texture without resampling the source. |
| A17 | Proposal removes an object or redraws a face | Reject the mismatched field and keep the source geometry. |
| A18 | Proposal adds a chromatic edge at unchanged luminance | Fail the correspondence check even if grayscale similarity is high. |
| A19 | Host tool cannot apply a native mask | Use the local mask route and report that the host did not apply a mask. |
| A20 | Host accepts one reference or cannot edit a source image | Choose an explicit route without dropping required inputs or claiming unsupported features. |
| A21 | Host hides model, seed, or cost metadata | Accept unknown optional metadata. |
| A22 | Host returns a thumbnail, remote path, partial result, or wrong page | Require local original bytes and matching identity before final acceptance. A partial result cannot complete the attempt. |
| A23 | Candidate has different dimensions or padding | Validate the declared mapping and leave the source geometry unchanged. |
| A24 | Timeout, cancellation, late completion, or unknown outcome | Reconcile the recorded attempt without submitting a duplicate. |
| A25 | Same artifact ingested twice, then changed bytes submitted | Accept the identical result again and require a new revision for different bytes. |
| A26 | GPU unavailable, lost, software-only, or short of memory | Report the actual backend, respect resource limits, and fall back or fail according to device policy. |
| A27 | CPU and hardware GPU compose the same approved layer | Use a physical DX12 or Vulkan adapter for tiled RGBA8 and RGBA16. Preserve alpha and protected samples exactly. Allow at most one unit of editable RGB difference. |
| A28 | Crash during import, merge, export, or update | Recover without changing original or accepted data. |
| A29 | Parallel work is incomplete, out of order, unauthorized or from an older plan | Recheck the live inputs and the issued plan. Accept only a complete current partition and preserve the last valid merge on error. |
| A30 | Repair changes a reviewed page | Invalidate the old review and require a fresh review in the declared mode. |
| A31 | Review row is absent or duplicated, or a repair is approved without a fresh Stage 5a pass | Block final export. A fresh Stage 5a pass in declared sequential mode remains valid. |
| A32 | Attempt or repair limit reached | Report the blocker without looping or marking the work complete. |
| A33 | Folder, CBZ, and PDF round trips with spreads and natural page sorting | Reopen the delivery and verify page count, order, dimensions, and decoding. Require exact pixels for lossless export and bounded RGB fidelity for JPEG export. |
| A34 | Windows, WSL, or remote paths contain spaces or Unicode | Transfer artifacts to the correct local environment and report paths that cannot be used. |
| A35 | Exercise all eighteen skill formats with Revayat Comic present | Use distinct package identity and assets. Leave Revayat Comic files untouched. |
| A36 | Core workflow runs with networking disabled and no MCP server | Complete the workflow using a valid local fixture exchange. |
| A37 | Already-colored page or unrelated palette edit | Skip unnecessary recoloring and image-tool calls. |
| A38 | Protection mask covers artwork that still needs color | Report insufficient coverage and block acceptance. |
| A39 | Proposal contains known source tone and valid smooth color | Apply source tone once and retain the approved smooth variation. |
