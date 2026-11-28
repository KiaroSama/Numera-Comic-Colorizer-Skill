# Upstream provenance and selective reuse

Numera Comic Colorizer Skill adapts Rust infrastructure and geometry code from the owner's `KiaroSama/Revayat-Comic-Skill` repository. The table below identifies which parts carry over and where they belong in the colorizer.

## Inspected upstream revisions

The original directive pinned `8aa9809b156223e18c2b3dc858ce1b809fb766d2` (`v2.0.5`, 2026-11-27). The latest local revision inspected was `e0da500fb0d4aba1c3a38e8ec2dc658ce8443941` (`v2.0.6`, 2026-11-27), eight commits later.

The upstream `revayat-comic-cli/Cargo.toml` declared `GPL-3.0-only`; its five plugin manifests declared `GPL-3.0-or-later`. On 2026-11-28, the rights holder (`KiaroSama`) licensed Numera Comic Colorizer Skill under `GPL-3.0-or-later` across its Rust crates, plugin manifests, and `LICENSE`.

## Upstream fixes after `8aa9809b`

- `419d291` / `e665c9c`: Fixed CLI review module shadowing in `review_pack.rs` and corrected how the CLI borrows review roots.
- `08c63ce`: Combined source region bounding boxes with local mask bounds and required non-empty protected Japanese targets.
- `025a694` / `df53fc3` / `02e51a6`: Verified content-addressed no-op repairs and alignment of padded windows around open balloons.
- `e0da500`: Limited open-balloon exclusions to text bounds and validated sparse external inputs.

## Adaptation map

| Source in Revayat Comic | Destination | Changes for the colorizer |
| --- | --- | --- |
| `rust/revayat-ir/src/{ir,workspace,journal,stages,runlog,context,batch,batch_plan}.rs` | `rust/colorizer-ir/src/` | Retain atomic journaled state, locks, digests, freshness checks, and bounded batch planning. Keep modules under 700 lines and use color, reference, mask, job, review, and recovery schemas. |
| `rust/revayat-io/src/{archive,readers,images,pdf,export,package,order,fsutil}.rs` | `rust/colorizer-io/src/` | Retain natural sorting, allocation guards, CBZ/CBR/PDF readers, and package readback. Keep original bytes immutable, verify lossless Flate PDF exports, and drop DOCX and text-rendering dependencies. |
| `rust/revayat-vision/src/{detect,masks,otsu,crops,qa}.rs` and `*core-rs` kernels | `rust/colorizer-vision/src/` and `rust/colorcore-rs/src/` | Use balloon and text geometry to protect pixels with `P/E/U/A/R` masks. Compose `region_flat` and `smooth_field` color in linear-light sRGB and check for new chromatic contours. Detection alone grants no permission to erase or recolor. |
| `rust/revayat-ir/src/review.rs` and `processing/review_pack.rs` | `rust/colorizer-review/src/` | Bind `review/ledger.json` receipts to artifact hashes, reject unknown and duplicate keys, record actual `review_mode`, and enforce `publication_gate`. |
| `rust/revayat-tools/src/install.rs` | `rust/colorizer-install/src/` | Keep modules under 700 lines. Retain transactional staging, digest checks, conflict detection, and rollback. Use distinct ownership markers so installation leaves Revayat untouched. |
| Five plugin manifests, `.agents/plugins/marketplace.json`, and workflow references | Root and plugin manifest folders, plus `skills/numera-comic-colorizer/` | Keep the five manifest shapes and the six-stage, seven-role workflow. Rewrite commands, prompts, and references for provider-neutral colorization. |

## Upstream modules and dependencies excluded

- Hosted OCR and translation HTTP/TLS dependencies (`ureq`, `rustls`, `ring`) and the MCP server runtime (`axum`, `tokio`).
- Persian typesetting, font shaping, and DOCX generation (`cosmic-text`, `harfrust`, `swash`, `layoutcore-rs`, `textcore-rs`; no direct `unicode-bidi` text-shaping usage, though `lopdf` pulls `stringprep` and `unicode-bidi` transitively for RFC 4013 PDF password handling).
- Balloon erasure and cleanup workflows, and bundled voice and humanizer assets.
- Inline Python CI packaging. The colorizer uses Rust `xtask` for packaging.
