# Upstream provenance and selective reuse

Numera Comic Colorizer Skill is a clean-room Rust implementation inspired by architecture concepts from the owner's `KiaroSama/Revayat-Comic-Skill` repository. No upstream source files were copied verbatim. The per-file copy and SHA-256 inventory contains **0 copied files**. The colorizer defines its own domain schemas and QA policy; there are no upstream schema or config assets to record as adapted file copies.

## Inspected upstream revisions

The original directive pinned `8aa9809b156223e18c2b3dc858ce1b809fb766d2` (`v2.0.5`, 2026-11-27). The latest local revision inspected was `e0da500fb0d4aba1c3a38e8ec2dc658ce8443941` (`v2.0.6`, 2026-11-27), eight commits later.

The upstream `revayat-comic-cli/Cargo.toml` declared `GPL-3.0-only`; its five plugin manifests declared `GPL-3.0-or-later`. On 2026-11-28, the rights holder (`KiaroSama`) licensed Numera Comic Colorizer Skill under `GPL-3.0-or-later` across its Rust crates, plugin manifests, and `LICENSE`.

## Upstream fixes after `8aa9809b`

- `419d291` / `e665c9c`: Fixed CLI review module shadowing in `review_pack.rs` and corrected how the CLI borrows review roots.
- `08c63ce`: Combined source region bounding boxes with local mask bounds and required non-empty protected Japanese targets.
- `025a694` / `df53fc3` / `02e51a6`: Verified content-addressed no-op repairs and alignment of padded windows around open balloons.
- `e0da500`: Limited open-balloon exclusions to text bounds and validated sparse external inputs.

## Architecture references

| Revayat reference | Colorizer implementation |
| --- | --- |
| Workspace journal, locks, and batch planning | `colorizer-ir` tracks atomic state, digests, and freshness for color, reference, mask, job, and review contracts. |
| Archive guards, natural sort, and package readback | `colorizer-io` keeps original bytes, reads CBZ/CBR/PDF, and checks lossless export. |
| Balloon and text geometry | `colorizer-vision` builds `P/E/U/A/R` masks. `colorcore-rs` applies linear-light color fields and checks for new chromatic contours. |
| Artifact-bound review packs | `colorizer-review` binds receipts to hashes, rejects duplicate or unknown keys, records `review_mode`, and checks publication. |
| Transactional installation | `colorizer-install` stages changes, checks digests, and rolls back failed installs with its own ownership markers. |
| Plugin layouts and six-stage, seven-role workflow | The colorizer ships its own manifests, marketplace indexes, commands and references. The [host layouts](plugin-installation.md) follow the discovery conventions used by [Understand Anything](https://github.com/Egonex-AI/Understand-Anything) and [Superpowers](https://github.com/obra/superpowers). |

## Upstream modules and dependencies excluded

- Hosted OCR and translation HTTP/TLS dependencies (`ureq`, `rustls`, `ring`) and the MCP server runtime (`axum`, `tokio`).
- Persian typesetting, font shaping, and DOCX generation (`cosmic-text`, `harfrust`, `swash`, `layoutcore-rs`, `textcore-rs`; no direct `unicode-bidi` text-shaping usage, though `lopdf` pulls `stringprep` and `unicode-bidi` transitively for RFC 4013 PDF password handling).
- Balloon erasure and cleanup workflows, and bundled voice and humanizer assets.
- Inline Python CI packaging. The colorizer uses Rust `xtask` for packaging.

## Colorization technique research and native toolkit

The region refinement, external detection proposal, and sparse color-hint additions use original Rust code and synthetic fixtures. No source files, model weights, or binary assets from the researched colorization projects are copied into the repository. [The transfer coverage map](colorization-transfer-coverage.md) records method inspiration, existing Numera equivalents, the separate character-reference work, and the boundary around external neural renderers. It also distinguishes the implemented flatting method from a complete upstream trapped-ball port and the existing field extraction from a dedicated CIELAB chroma upsampler.

## Builder publication and output directories

Colorizer's final export uses the current committed project, human cast approval when a cast registry exists, page QA, and an artifact-bound review ledger. The CLI and Rust library hold one workspace lock through verification of the staged output and recheck approval before publishing. The destination directory and the temporary staging directory stay open throughout export. Linux publishes relative to those open directories; Windows holds their names against replacement. [Builder publication approval](https://github.com/KiaroSama/Numera-Comic-Builder/blob/a9a27ff4c2cee668861e6a14ef33d962af3f35e3/rust/builder-delivery/src/publication.rs) · [Builder directory handling](https://github.com/KiaroSama/Numera-Comic-Builder/blob/a9a27ff4c2cee668861e6a14ef33d962af3f35e3/rust/builder-render/src/output.rs)
