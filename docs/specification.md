# Numera Comic Colorizer Skill specification

Numera Comic Colorizer Skill (`numera-comic-colorizer` / `numera-comic-colorizer.exe`) is a pure Rust colorization toolkit for manga, manhwa, manhua, and comics, delivered as an agent skill in five plugin distributions (`plugin.json`, `.claude-plugin/plugin.json`, `.codex-plugin/plugin.json`, `.cursor-plugin/plugin.json`, `.antigravity-plugin/plugin.json`) plus `.agents/plugins/marketplace.json`.

- Repository: `https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill`
- License: `GPL-3.0-or-later`
- Toolchain: Rust `1.100.1`, edition `2024`, workspace resolver `3`
- Release targets: Windows x64 (`x86_64-pc-windows-msvc`), Windows arm64 (`aarch64-pc-windows-msvc`), Linux x64 (`x86_64-unknown-linux-gnu`), and Linux arm64 (`aarch64-unknown-linux-gnu`). macOS and 32-bit targets are excluded.
- Branding: this project ships without a logo or embedded binary icon.
- Upstream baseline: selective adaptation from `KiaroSama/Revayat-Comic-Skill` inspected through `e0da500fb0d4aba1c3a38e8ec2dc658ce8443941` (`v2.0.6`, compared against `8aa9809b156223e18c2b3dc858ce1b809fb766d2`).

## Core requirements (R01 to R16)

| ID | Requirement | Primary crates and assets |
| --- | --- | --- |
| R01 | Pure Rust runtime and maintenance tooling with zero Python, Node.js, OpenCV, local diffusion, or C-codec runtime dependencies | Workspace root, `xtask` |
| R02 | Selective Revayat Rust module reuse with recorded provenance and retained attribution | `docs/upstream-provenance.md`, `LICENSE` |
| R03 | Five synchronized plugin distributions sharing one canonical skill source | Five manifests, `.agents/plugins/marketplace.json`, `skills/numera-comic-colorizer/` |
| R04 | Six-stage, seven-role logical workflow (1, 2, 3, 4, 5a, 5b, 6) and default worker policy | `skills/numera-comic-colorizer/references/`, `colorizer-ir` |
| R05 | Detect and prioritize user locks and local colored pages or covers before external search | `colorizer-io`, `colorizer-vision`, `colorizer-ir` |
| R06 | Bounded external anime and web reference ingestion with source provenance and conflict tracking | `colorizer-ir`, `references/reference-research.md` |
| R07 | Character, state, outfit, material, palette, style, and scoped lighting continuity | `colorizer-ir`, `colorizer-review` |
| R08 | Preserve source artwork so model RGB acts only as a bounded color proposal | `colorcore-rs`, `colorizer-vision`, `colorizer-review` |
| R09 | Zero changed samples in protected (`P`), uncertain (`U`), and unauthorized (`!E`) canonical pixels | `colorizer-vision`, `colorcore-rs`, `colorizer-review` |
| R10 | Zero required provider, server, model ID, API key, HTTP or TLS client, or MCP client in Rust core | `colorizer-host`, `deny.toml`, `xtask` |
| R11 | Single provider-neutral local job, attempt, and result exchange contract for native, MCP, or fixture tools | `colorizer-host`, `schemas/`, `examples/host-exchange/` |
| R12 | Safe PNG, JPEG, WebP, TIFF, CBZ, CBR, and PDF import. Verified lossless export by default, with optional JPEG encoding for delivery only | `colorizer-io`, CLI |
| R13 | Optional `wgpu` compute (`--device auto\|gpu\|cpu`, 512 MiB working buffer budget) with CPU parity fallback | `colorcore-rs`, `colorizer-gpu` |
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

For every canonical source pixel `x`:

```text
if P[x] || U[x] || !E[x] {
    output[x] = original_canonical_pixel[x];
} else {
    output[x] = source_driven_color_composite(source[x], color_field[x], A[x]);
}
```

Final protected-pixel restoration runs in canonical encoded representation after all color math, GPU compute, filtering, or quantization. The invariant applies to `work/rendered/` and to decoded lossless deliveries. JPEG deliveries may change decoded samples; they never replace the approved working pages or the files under `work/originals/`.

## Export quality

`export --quality` accepts `very-low` (JPEG 50), `low` (JPEG 68), `medium` (JPEG 82), `high` (JPEG 92), and `lossless` (default). Lossless delivery uses PNG folders, CBZ, or Flate-compressed raster PDF. For the four JPEG levels, the pure Rust encoder writes `.jpg` pages in folders and CBZ or `DCTDecode` raster streams in PDF. `preview` has no quality option and writes a lossless PNG folder.

`qa package` detects the encoding and reopens the delivery. It checks exact pixel equality for lossless exports and reports `lossless_verified: true`. For JPEG exports it checks page count, natural order, exact dimensions, valid decoding, and bounded RGB fidelity, and reports `lossless_verified: false`.

## Acceptance matrix

These cases define the expected behavior. The offline evaluation command is `cargo run --locked -p xtask -- evaluate --offline`. For optional live results, use `cargo run --locked -p xtask -- evaluate --live-results <manifest>`. Neither command requires a `.cargo/config.toml` alias. See [verification](verification.md) for results and pending checks.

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
| A16 | Hatching, screentones, speed lines, or faint scanned detail | Preserve geometry and texture without destructive resampling. |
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
| A27 | CPU and hardware GPU compose the same approved layer | Keep protected samples exact on both. Editable samples must meet the documented tolerance. |
| A28 | Crash during import, merge, export, or update | Recover without changing original or accepted data. |
| A29 | Parallel result uses an old palette, mask, or scene context | Reject stale work and keep current canonical state. |
| A30 | Repair changes a reviewed page | Invalidate the old review and require a fresh review in the declared mode. |
| A31 | Review row is absent or duplicated, or a repair is approved without a fresh Stage 5a pass | Block final export. A fresh Stage 5a pass in declared sequential mode remains valid. |
| A32 | Attempt or repair limit reached | Report the blocker without looping or marking the work complete. |
| A33 | Folder, CBZ, and PDF round trips with spreads and natural page sorting | Reopen the delivery and verify page count, order, dimensions, and decoding. Require exact pixels for lossless export and bounded RGB fidelity for JPEG export. |
| A34 | Windows, WSL, or remote paths contain spaces or Unicode | Transfer artifacts to the correct local environment and report paths that cannot be used. |
| A35 | Install the five plugin packages with Revayat Comic present | Use distinct package identity and assets. Leave Revayat Comic files untouched. |
| A36 | Core workflow runs with networking disabled and no MCP server | Complete the workflow using a valid local fixture exchange. |
| A37 | Already-colored page or unrelated palette edit | Skip unnecessary recoloring and image-tool calls. |
| A38 | Protection mask covers artwork that still needs color | Report insufficient coverage and block acceptance. |
| A39 | Proposal contains known source tone and valid smooth color | Apply source tone once and retain the approved smooth variation. |
