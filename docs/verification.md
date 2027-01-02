# Verification

## Release 1.7.0

Version 1.7.0 pins Rust `1.101.0`, updates `rars` to `0.13.7` (replacing Windows `chrono` with `time ^0.3.55` and closing `RUSTSEC-2026-0543`), bundles four native editorial writing skills (`persian`, `persian-writing`, `avoid-ai-writing`, and `ux-writing`) alongside the two colorizer workflow skills, merges PRs `#51` through `#66`, and adds pure-Rust and GPU tile-reuse optimizations documented in [performance](performance.md).

1. `cargo tree -i chrono` confirmed zero `chrono` entries in the workspace dependency graph, `cargo deny --locked check` passed (`advisories ok, bans ok, licenses ok, sources ok`), and `colorizer-io --test cbr_rar` passed all 5 RAR4, RAR5, encrypted, and multi-volume fixtures.
2. `check-host-plugins.sh` and `claude plugin validate .` verified all 6 bundled skills across all 18 host layouts, with `.hermes-plugin/plugin.yaml` formatted as standard YAML.
3. Targeted tests across `colorcore-rs` (`--lib`, `compose_budget`, `preservation`, `rendered_gain`, `edge_polarity`), `colorizer-gpu` (`--lib`), `colorizer-vision` (`--lib`, `protection`, `flatting`), and `colorizer-review` (`gates`) all passed with bit-exact parity (`2.28–2.37×` faster 6-stage synthetic 1024×1536 pipeline, zero protected pixel diffs).
4. `rust/colorizer-install/src/inventory.rs` retains the legacy `1.6.1` detection literals intentionally so older installs upgrade cleanly to the 6-skill layout.

## Patch 1.6.1

1. Validate a project record with a zero render revision. The public schema and Rust validator must reject it. A page with no render may still record an original review at revision zero.
2. Try zero and duplicate mask revisions. Both must fail before the transaction writes files. Recovery must still handle duplicate entries in an older journal.
3. Scale a 25 × 25 sample to one pixel. Both validation and registration should accept the rounded scale. Keep rejecting out-of-bounds padding and nonuniform transforms.
4. In an 8-bit and a 16-bit render, change the alpha channel of an editable pixel or change RGB at zero mask coverage. Either change must block approval. Confirm that unchanged pixels still pass.
5. Hold each of the import and project locks exclusively. Both `estimate` and `storage-report` must refuse the busy workspace. Repeat after releasing the lock and confirm that the project and logs are unchanged.
6. Reject a candidate whose earlier host attempt remains pending. After restoring the valid history, verify that the original candidate is eligible again.
7. Check that a review ledger at the 16 MiB read limit round-trips. A larger replacement must leave the previous file intact.

The lockfile updates pic-scale to 0.7.18 and rustix to 1.1.7. CI checks the pinned Semgrep image, the schema validator with typing-extensions 4.16.0, the Claude 2.1.355 registration fixture and the projection comparison before signing. The [Naga limitation](known-limitations.md) still applies.

## Checking a RAR update

`rars 0.13.7` resolved [RUSTSEC-2026-0543](https://rustsec.org/advisories/RUSTSEC-2026-0543.html) by replacing the Windows `chrono` dependency with `time ^0.3.55`. Releases `0.13.2` through `0.13.5` remain excluded in `.github/dependabot.yml`. For any future `rars` update:

1. Link the upstream change and inspect the candidate manifest and resolved lockfile. An unknown target graph keeps the pin in place.
2. Check `cargo tree --locked --target TARGET --edges normal,build` for x86_64-pc-windows-msvc, aarch64-pc-windows-msvc, x86_64-unknown-linux-gnu and aarch64-unknown-linux-gnu. Reject a candidate that restores the Windows chain on either architecture.
3. Require clean `cargo-audit` and `cargo-deny` results. Compare the same supported CBR page order, digests and decoding against the pinned build. Encrypted, corrupt and multipart fixtures must still take their documented failure paths without partial publication.
4. A candidate that passes every check is eligible for a separate reviewed update. Record the exact upstream version, target graphs, checks and fixture results.

## Private review and resource checks

A34 checks Unicode and spaces in the active local filesystem. A local pass cannot establish WSL or remote transfer behavior. A36 exercises an offline fixture locally. The Linux acceptance job runs the evaluator in an isolated network namespace and records `network=isolated_linux` only for that run. A local offline command by itself does not demonstrate network isolation.

Run `storage-report --project BOOK` and `estimate --project BOOK` before composition. Compare the project, lock and log bytes before and after. Count hard links once in the unique total. An unknown total must stay unknown. A memory estimate covers managed buffers only.

After human cast approval, run `private-proof --project BOOK --out draft.proof.pdf` in a separate review directory. Check the unfinished label on every page. A second attempt to the same path must fail. Copy the proof to a normal PDF filename and confirm that `qa package` rejects it even after the book passes review. Verify an independent final export as the positive control.

## 1.5.1 checks

Run `cargo run --locked -p xtask -- verify-live path/to/manifest.json` to check one private A22 bundle. It uses the same validator as the acceptance matrix and returns a failure status when the host receipt is missing. Keep the manifest, artwork and review files together outside version control.

One 1404 × 2000 illustration passed A22 using a built-in image editor. The host returned a 1051 × 1496 original with a declared scale. Independent review caught color in a cutout on the first pass. After correcting the masks and submitting a fresh proposal, CPU composition with `--mode smooth-field --chroma-only` changed 54,647 pixels. All 2,753,353 inactive or guarded pixels and all alpha samples matched the source. The render differed from the flat control at 14,030 pixels. The review ledger, source-bound receipt and lossless CBZ passed verification. The receipt attests to the host exchange. It cannot independently authenticate the provider or approve other pages.

Targeted tests cover first-use Windows profile redirection, lock contention between processes, rejection before oversized allocations, rollback and exact RGB and RGBA samples at both PNG depths. On a packaged Windows host, test first use with a new lock directory and repeat the update preview after installation.

## 1.5 release checks

Run both device checks on the same workstation. The CPU diagnostic skips GPU discovery. The strict GPU diagnostic must show a hardware adapter or fail. The local development tests on an RTX 4070 Ti measured a maximum editable RGB difference of zero on both RGBA8 and RGBA16 with DX12 (32.0.16.2147) and Vulkan (621.47). Protected samples and alpha matched. These checks cover the test images and the composition kernel.

A separate paired-edition trial used a built-in image editor to propose color for one page. The raw proposal changed lettering and had a different resolution. The guide projector applied the chroma to each edition's own scan. It changed 1,498,568 pixels on the 1404 × 2000 scan and 825,817 on the 1115 × 1600 scan. All 1,129,392 and 728,910 guarded pixels respectively matched the imported sources. This is a projection test. Full chapter approval and A22 require separate evidence.

Before signing, CI checks the embedded PNG on all four targets and seven icon sizes in both Windows executables. The coverage workflow publishes measured lines for the exact commit. The resolver checks the eight CI jobs, coverage and Gitleaks on both pushes. Only the main push deploys the coverage badge. Both Dependency Audit jobs and Semgrep SAST must pass on main.


## PDF color and delivery regressions

| Check | Required result |
| --- | --- |
| Put the [green JPEG](https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill/blob/946c09d18dfb7a0e37407ecf2797265796c03899/tests/fixtures/rasters/README.md) in an image object, a Flate wrapper and an inline image. Include an ordinary JPEG control. | At 72 DPI all 256 pixels remain green. Check both copies of the original file, the digest, a lossless PDF export and its verification. The Linux x64 summary records the renderer and imported values. |
| Change the declared dimensions, truncate a scan or reduce the budget to 255 pixels. | No project is published. A corrected retry in the same workspace succeeds. |
| Give the JPEG and PDF conflicting transforms, put a swatch in a referenced Form, and leave an oversized unused Form in the file. | The Adobe APP14 marker takes precedence. With neither setting, three components default to YCbCr. Only reachable resources affect the rendering copy. |
| Split an inline JPEG across three page streams and use a named RGB space in inherited resources, a Form and a shared page. | Preserve the image in all valid contexts. Reject missing or incompatible color mappings. Do not modify content shared with another page. |
| Check a Type 3 font with a local RGB name and one that inherits its page mapping. Exercise the resource work limit. | Resolve colors in each scope and reject a conflicting shared use. Accept the exact budget and reject a larger batch before adding it. |
| Change the page count, parent or child list. Remove a checksum byte or append data to a color or alpha stream. | Verification fails even if a permissive reader can still display the page. The unmodified file passes. |
| Change the EXIF orientation in a PDF JPEG or mix recompressed pages with exact pages. | Reject inconsistent packages. Preserve original JPEG passthrough in a lossless CBZ. |
| Check a real 16-bit PNG file above 128 MiB on Linux x64. | Directory and CBZ delivery checks accept approved bytes. Fresh imports keep their original limits. The test uses legal ancillary chunks to isolate file length from pixel count. |

See [Hayro's DCT reader](https://github.com/LaurenzV/hayro/blob/3edadef18b22fa36c9e836306beac99282fa1ff7/hayro-syntax/src/filter/dct.rs), [the upstream JPEG reproduction](https://github.com/etemesi254/zune-image/issues/496), [RFC 1950](https://www.rfc-editor.org/rfc/rfc1950.html) and [flate2 stream completion](https://docs.rs/flate2/1.1.11/flate2/enum.Status.html).

## Dependency refresh after 1.2.3

The 1.2.4 lockfile includes these updates and a separate decoder for JPEGs with split component scans.

| Package | Previous | Updated | Upstream changes |
| --- | --- | --- | --- |
| `pdf-writer` | 0.15.0 | 0.16.0 | [Release notes](https://github.com/typst/pdf-writer/releases/tag/v0.16.0). The moved `ChoiceOptions` API is unused here. Its Rust 1.88 minimum is below the pinned toolchain. |
| `pic-scale` | 0.7.16 | 0.7.17 | [Release notes](https://github.com/awxkee/pic-scale/releases/tag/0.7.17). Used by `hayro` when rasterizing PDFs. |
| `pxfm` | 0.2.1 | 0.2.2 | [Release notes](https://github.com/awxkee/pxfm/releases/tag/0.2.2). Used by `pic-scale` and the `moxcms` image color conversion path. |
| `tracing` | 0.1.44 | 0.1.45 | [Release notes](https://github.com/tokio-rs/tracing/releases/tag/tracing-0.1.45). Used by the logging layer. |
| `jpeg-decoder` | New | 0.3.2 | [Decoder API](https://docs.rs/jpeg-decoder/0.3.2/jpeg_decoder/struct.Decoder.html). Decode affected sequential JPEGs within the input budget. |

On all four native targets, check PDF crop, rotation, physical page size, alpha, 16-bit samples, ICC profiles, source preservation and export quality. Check the normal dependency graphs, `cargo audit --deny warnings`, `cargo deny --locked check` and the dry-run update report. Windows still needs the exact `rars` 0.13.1 constraint described below.

The SARIF uploader is pinned to [CodeQL Action 4.39.7](https://github.com/github/codeql-action/releases/tag/v4.39.7), commit `536ab0cf61cdc964bbc218ac93b5274e7c297b2c`. GitHub's [advisory](https://github.com/github/codeql-action/security/advisories/GHSA-r4rr-x8p7-qv2x) concerns credentials passed to `init`. This repository's tracked workflow uses `upload-sarif`, so the update does not establish that credentials were exposed here. Verify the Semgrep upload and the primary CI matrix on the published commit.

## Recovery and release checks in 1.2.3

| Scenario | Expected result |
| --- | --- |
| A coordinator reissues a batch, changes a page input, or receives an incomplete partition | Old receipts fail even when the project revision stays the same. The previous successful merge survives. A fresh complete batch can merge. |
| A coordinator restores a previous plan and its receipts, changes a worker's role or mixes generations | A29 exercises two CLI generations on three pages. A rejected merge keeps the prior result intact. |
| A worker uses an approved image that no palette swatch cites | Both planning and merge check the file against its reference bank record. An edit blocks reuse until the original is restored or a new plan uses the approved replacement. |
| Several pages share a single PDF | Each command checks the original once and binds its digest to each page. Tampering with the PDF blocks a later merge. |
| An update drops a skill, a required loader or a linked document | All 18 formats reject incomplete bundles before replacing files. The direct directory tests also check ownership and rollback. |
| An installer finds separate files with identical bytes or a changed backup | Preserve the ambiguous files and journal. Retry only after resolving the conflict. |
| A mixed import stops after its first commit | The first revision already contains the correct page class and color ratio. A retry preserves source order and bytes. |
| A prepared job loses its palette, style, scene, mask, raster or region file | The two recovery commands and a fresh reservation agree on the blocker. Restoring the current input allows the first attempt. |
| Local review finishes before a host response | Reconcile the outstanding attempt. A late result leaves the approved layer and review intact. A retry requires an explicit reopen. |
| A QA report is stale, a policy file changes or a pack write fails | Recheck before delivery. Preserve the prior artifacts and charge a completed repair only once. |
| An older report has no render revision or policy digest | A pack refresh must reproduce the finding for the same rendered bytes. If the criteria are missing, restore the policy or run an explicit QA check. |
| A dark host outline moves one to three pixels | Compare both sides of the line, protected and uncertain pixels, thin strokes, highlights and neighboring materials. |

CI validates the four platform ZIPs and both plugin-only ZIPs. It checks the portable inventory and the isolated Antigravity root, then exercises installation, preview, update and removal. The [host guide](plugin-installation.md) separates the 15 project choices from user-selected directories. These checks cover file layouts and local adapters. A host's own marketplace may still require approval.

The Linux x64 job runs both CPU timing entry points separately from the workspace suite. The dependency job checks the lockfile and reports available updates. The projection check verifies the [rust-anything 5.2.0 archive](https://github.com/erkamyaman/rust-anything/releases/tag/v5.2.0) against its pinned SHA-256 before comparing the reference and Rust implementations.

Installer validation reads CommonMark link events using [pulldown-cmark](https://docs.rs/pulldown-cmark/0.13.6/pulldown_cmark/) with default features disabled. Keep positive controls for complete bundles and reject omissions for titled, bracketed, reference-style and percent-encoded paths. Code examples and external URLs do not add local files to the inventory.

## Input checks in 1.2.4

| Exercise | What to verify |
| --- | --- |
| Reopen a mixed chapter with an accepted color insert | The insert leaves the queue only after review. Losing the ledger or a current QA receipt blocks that page without spending another attempt. Restore the evidence and recheck it. |
| Prepare seven direct colors and a named swatch | Verify the region count, RGB, exact bounds and interior pixels against the reviewed labels. Repeat with a palette-only route and check the same colors without targets. Empty mappings or a changed prompt must block fresh admission. |
| Correct a manual color after an older candidate arrives | Prefer the complete verified result. A corrupt attempt history or candidate archive cannot hide a compatible, verified older result. Without `--job`, report the first verification error if no result passes. With `--job`, a checked candidate must report its own verification error. Restore a complete result and select a legacy job that omits targets and has a malformed archive. Expect `selected job is ineligible` because the complete result takes priority. Verify that the previous render stays intact. |
| Diagnose a proposal without choosing a job | In a single-job fixture, damage the request, history, active receipt and archived receipt one at a time. Automatic composition must report `VALIDATION` with the job ID and JSON error. Verify both the previous render and the damaged records byte for byte. Restore the original files and compose again. Unrelated filenames must stay out of the diagnostic. |
| Check the structure of unrecorded requests | Compare the required fields in `schemas/render-job.schema.json` with the CLI reader by omitting one field at a time. Try an empty object, a missing prompt and an array in place of the mask revision. Each parses as JSON and fails request decoding. Preserve the extra files outside the fixture and verify recovery. |
| Compare the request filename and recorded ID | Change only the ID in the fixture's request. Both status and composition must identify the managed filename ID and withhold the conflicting ID. Restore the file, introduce a stray copy, and confirm the diagnostic discloses neither its name nor its embedded ID. Isolate the copy intact outside the project. Recheck status, composition and the job records. |
| Resolve two verified candidates on the same page | Require an explicit `compose --mode smooth-field --job <job-id>` choice. Refuse stale, duplicate, lower-priority or unrelated choices. Repeat `--job` for a second page in reverse page order. Check each render against its own choice and confirm all attempt histories are unchanged. |
| Remove a pending job's prompt | Record a matching cancellation without an image. Refuse an altered event history. Require the original prompt for image ingestion and retry. |
| Remove a legacy PDF original or replace it with a directory | Both export and package verification must explain how to reimport the PDF. Keep the previous package intact. Restore the exact original and verify both the existing package and a new export. |
| Replace a reviewed file with an oversized one | Bound the hash input before decoding. Keep the page blocked until its verified bytes are restored. |
| Try 15 invalid sidecars, then a corrected XML declaration in each folder, CBZ and CBR | The failed import publishes no project. Retry in the same workspace preserves the Unicode title and direction. Changing only the declaration in an exported CBZ must fail package review. |
| Submit an animation or a multipage scan | The attempt stays open for a valid still image. Replacing stored pixels or changing an attempt receipt blocks composition until the verified original and receipt agree again. |
| Load the [solid green JPEG](https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill/tree/main/tests/fixtures/rasters) | All 256 pixels stay near RGB (0, 255, 0) in the reference, canonical page and verified host image. The original bytes stay intact. Package QA accepts the JPEG against an independent green PNG, reports lossy delivery and rejects a dark replacement. If an older project's canonical pixels differ, CBZ export must preserve the reviewed pixels and keep the original file intact. |
| Store a protection plane as RGB, a label map as PNG8 or a guide mask as an animated or sub-byte PNG | Reject the file even when implicit conversion would produce the same mask values. Restoring the original planes restores the operation. |
| Inspect the offline CI artifact | Each of the 39 rows must match its fixture and explain the outcome. A22 stays pending without a live exchange. A27 can only pass when the evaluator reports physical GPU use for both sample depths. |

The CI summary links every case to the run's complete JSON report. The gate rejects 14 inconsistent reports, including a flipped GPU claim with matching counts and a CPU fallback at just one depth. A live exchange and workstation certification each require separate evidence.

The four native jobs run the metadata suite again through each extracted executable. Check the ZIP's Markdown links, then confirm that the official Claude CLI validates the plugin and marketplace, installs the bundle in an isolated profile, lists the installed plugin, discovers all six bundled skills and uninstalls the plugin. After publication, the read-only release job repeats the installation from the signed `plugin-portable` download. It compares both Claude manifests with the tagged source first.

After publication, a fresh runner with read-only access downloads all 24 assets and verifies the signed checksums, publisher files and six ZIP signatures against the tagged source. Each ZIP must pass its integrity check and match both its embedded source revision and GitHub workflow attestation. The public provenance record must identify the same version, source commit, CI run and release run.

## Host packages and dependency checks in 1.2.2

Each native job reopens the portable ZIP, installs both skills for every [host layout](plugin-installation.md), updates the installation and removes it while retaining an unrelated skill. Installer tests cover an incomplete skill pair, missing Hermes entry files and source tampering between planning and staging. Download `colorizer-offline-acceptance` from the CI run for individual A01–A39 results.

`bash .github/scripts/check-host-plugins.sh` checks the Codex marketplace policy, the Hermes registration API, both OpenCode APIs and the Pi package declaration in isolation. Codex rejects an unknown authentication policy before it can list the plugin. The catalog uses `ON_INSTALL`, the [Codex default](https://github.com/openai/codex/blob/rust-v0.177.3/codex-rs/core-plugins/src/marketplace.rs#L172-L179). To check actual discovery, follow the [Codex installation steps](plugin-installation.md#codex) in a fresh profile.

The dependency floor for `serde_json` is 1.0.157 to address [RUSTSEC-2026-0649](https://rustsec.org/advisories/RUSTSEC-2026-0649.html) and [RUSTSEC-2026-0650](https://rustsec.org/advisories/RUSTSEC-2026-0650.html). The lockfile retains both required `rustc-hash` series. The Windows dependency in `rars` 0.13.2 through 0.13.4 still prevents an upgrade from 0.13.1. Keep checking newer releases against the advisory policy.

## Audit round 08

The four signed v1.2.0 ZIPs each contained 59 entries. Their archived README linked to 12 missing local destinations, including the correspondence fixture and manual manifest. The packager now names the public guides and example files explicitly. Its unit test checks the README links and compares the eight correspondence resources with the source bytes. Each native CI job verifies the ZIP checksum, extracts it into an empty directory, runs the legacy cast check, rebuilds the bundled request, imports the sample result and renders with zero protected pixel changes. [Original release](https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill/releases/tag/v1.2.0)

The CLI regression fixtures check the actual serialized 16 MiB boundary and the integrity of prior artifacts after rejected palette or reference updates. A two-page host fixture also exercises a later immutable request conflict, preserves prior files and retries the batch. The journal recovery suite checks interrupted creation of a new request and retention of existing requests, prompts and attempt history.

A correspondence re-review copies an explicitly supplied confidence into a provisional or newly retargeted anchor. Omission retains its previous value, and an explicit zero updates it. An unchanged, verified anchor retains its reviewed confidence. The regression follows the draft through palette publication and checks that another anchor and its original correspondence record remain unchanged.

The published v1.2.0 CLI generated identical host prompts when two reviewed crops for one material were swapped between regions. The job initializer now carries the reviewed selection by page and label. The CLI writes the selected association into its prepared prompt. The Rust `build_repair_prompt` helper includes the selection for the requested region. The CLI repair commands return a repair plan. Prepare a pending legacy request again before submission if a region mapping has multiple material samples and lacks `selected_material_ref_id`.

The initial round-08 native run recorded subprocess timeouts in the Windows x64 CLI fixtures. The Windows CI test harness now runs its tests serially and allows each fixture process up to 90 seconds to exit. The fixtures retain their original output, state and byte-level assertions, and the native job remains time-bounded. [Initial CI](https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill/actions/runs/47403629996/job/145288363539)

The workspace uses lopdf 0.48.0. Its PDF real objects accept f64, while the project's saved geometry retains f32 precision. The PDF tests include a finite source value above the representable f32 range and require import to reject it. [Upstream release](https://github.com/J-F-Liu/lopdf/releases/tag/v0.48.0)

The v1.2.1 release used wgpu 30.0.2. The wgpu 31.0.1 update removes the obsolete `parking_lot` feature and waits for the specific native queue submission that produced each tile. If the queue refuses a submission after reporting device loss, automatic mode retries the page on CPU. Other refusals return a backend error before readback. The `native_queue_reads_back_each_submitted_tile` test checks two tiles through the native WGSL pipeline and can run on software Vulkan. A hardware parity claim requires fresh workstation evidence tied to the release commit. The 1.2.2 release defers A27 until a physical adapter is available. See [the release procedure](../README.md#releases-and-tags). [wgpu release](https://github.com/gfx-rs/wgpu/releases/tag/v31.0.1) · [Queue submission contract](https://docs.rs/wgpu/31.0.1/wgpu/struct.Queue.html#method.submit)

## Character correspondence verification

The repository-owned [contract example](../examples/character-correspondence/) exercises request preparation, import, palette publication, hints, required material attachments, and native masked composition. It uses hand-authored geometric flats for two characters, including one coat in two distinct appearance states. The Linux fixture used CPU through `--device auto` and reported `No hardware DX12 or Vulkan GPU found`. Record reference-specific visual acceptance and physical GPU results separately for each authorized run. [Live acceptance procedure](character-correspondence-acceptance.md)

## Active cast appearance

A managed project checks each active named binding against the accepted character and exact appearance state. The check covers native composition, host job preparation and admission, and guide-color application. Manually chosen RGB and explicit non-cast props remain valid inputs. Image-derived colors also require the approved sheet digest and a crop inside an approved view. A palette can hold unused generic swatches for other appearances.

The [tests-only CI run](https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill/actions/runs/47116532651) reproduced the same bug on Linux and Windows, x64 and ARM64. A packet that accepted only `character-1:summer` allowed composition to color 640 pixels with `character-1:default`. The matching-state and legacy controls passed. Permanent tests exercise the wrong state, later-page rollback, matching manual color, declared props, unused palette entries, and the host and guide entry points.

To use a new appearance, amend the roster, register the required sheet, and accept the resulting packet before activating the swatch.

## Audit round 07: reviewed masks and publication contracts

The baseline is `main` at `b64b0a7426c63fb34baec3c80e6cd006f39c04ca`, workspace version `1.1.0`. Its [eight-job CI run](https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill/actions/runs/46941487758) succeeded on all four supported native platforms. The Linux x64 workspace log records 260 passing tests and two ignored invocations of the same opt-in timing benchmark, through its test and bench targets. Doctests also passed.

Six new regression tests were first committed without the runtime fixes at `5a2d3a8b36b4073b4b12df4beaf0e19911dddc95`. The [regression-only CI run](https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill/actions/runs/47014049400) demonstrated five expected failures in the Linux x64 workspace: the label-refinement case, the projection-receipt case, and all three negative cast-gate cases. The legacy/approved-cast positive control passed. Existing test targets remained enabled. Local full-workspace compilation encountered disk and shared-memory limits before tests could run; those environment failures are not reported as application test results.

| Contract | Repair and acceptance coverage |
| --- | --- |
| Reviewed artwork after label refinement | `masks refine` uses the existing label-only revision validator, which verifies unchanged source and P/E/U/A planes before carrying the artwork review to the next mask revision. Detection imports still use the generic revision path. A sparse-artwork CLI fixture splits two disconnected subjects into separate labels, verifies all four authorization planes stay byte-equivalent, preserves the review and predecessor digest, and retains the reviewed coverage verdict. |
| Native projection receipt provenance | `masks guide-colors` compares guide, artwork, target-guard and donor-guard digests with the archived request, and requires the registration count to match a nonempty panel list of at most 256 entries. Tests use two real projections, rehash altered receipts, and reject mixed input identities before changing accepted state. Missing/null receipt counts and missing/null/non-array/empty/oversized request panel lists are rejected; altered request archives have consistent paths and hashes so unrelated binding errors cannot mask the validation. Restoring the original projection succeeds. |
| Public publication reports | Both public publication-gate APIs now include current cast approval in the common assessment and return an actionable blocker. The export approval object's retained workspace lock, cast digest and final recheck remain intact. Tests cover pending, rejected and missing managed registries, compare the reports with actual blocked export, and retain legacy and explicitly approved exports. The original defect was a false-positive gate report, including for the live evaluator; actual CLI export already rejected these states. |

The dependency refresh updates ten compatible transitive packages: `android_system_properties 0.1.7`, `anstream 1.0.1`, `anstyle 1.0.15`, `anstyle-parse 1.0.1`, `anstyle-query 1.1.6`, `anstyle-wincon 3.0.12`, `arrayvec 0.7.9`, `colorchoice 1.0.6`, `image-webp 0.2.5` and `zune-core 0.5.4`. Cargo resolves their platform support dependencies under Rust `1.100.1`; the RAR4/RAR5 and malformed/encrypted/multivolume fixtures remain part of the full native matrix. Version updates are maintenance, not evidence of a vulnerability in the earlier locks.

The attempted `rars 0.13.2` update failed the unchanged `cargo audit --deny warnings` gate because its mandatory Windows dependency introduces `chrono`, which [RUSTSEC-2026-0543](https://rustsec.org/advisories/RUSTSEC-2026-0543) marks unmaintained with no patched version. Disabling rars default features does not remove this target dependency. Retain the previously used, policy-compatible `rars = "=0.13.1"` and remove the orphaned chrono dependency tree. The [registry index](https://index.crates.io/ra/rs/rars) lists the same mandatory Windows dependency in 0.13.3 and 0.13.4. Dependabot excludes exactly those three releases. Later versions remain eligible for review. Revisit this constraint when upstream removes that dependency, without adding an advisory exception or suppressing audit warnings. [Upstream manifest](https://github.com/bitplane/rars/blob/v0.13.2/crates/rars/Cargo.toml) and [Dependabot ignore semantics](https://docs.github.com/en/code-security/reference/supply-chain-security/dependabot-options-reference#ignore).

That round used the verified Semgrep `1.189.0` multi-platform image digest. Its projection verifier used `rust-anything 5.1.1` and its official archive SHA-256, with timestamped INFO/WARNING/ERROR/DEBUG diagnostics. A local run passed 608 exact recorded comparisons, all six reference lines, the four Rust assertions, and 46 fresh plus 50 perturbed held-out inputs (seed `315838329`). Its complete record/build/diff/gate sequence must pass on CI too; do not relax tolerances, suppress cases or add waivers to make an update pass. Primary references: [rars release](https://github.com/bitplane/rars/releases/tag/v0.13.2), [Semgrep release](https://github.com/semgrep/semgrep/releases/tag/v1.189.0), [Semgrep image metadata](https://hub.docker.com/v2/repositories/semgrep/semgrep/tags/1.189.0), and [projection verifier release](https://github.com/erkamyaman/rust-anything/releases/tag/v5.1.1).

Independent verification of the published `v1.1.0` bytes on 2026-12-03 checked the signed checksum manifest, all four ZIP signatures against the pinned publisher key, per-file checksums, all 56 members per archive, platform headers, package version fields and source provenance. The shared non-binary contents agree across all platforms. Release executables were not run during that byte check; the presence of Windows certificate tables alone does not establish Authenticode chain or timestamp trust.

Palette archive coverage includes mismatched revisions, stale digests, missing or changed backing files and a restored retry. Linux CI also streams a capability observation through a named pipe while another command commits a palette revision, then checks the prepared job against the current palette. The snapshot-based Rust API remains available for deliberate in-memory inputs.

The former manual-only CI policy was superseded in 1.5. Every push now starts CI. Before merge, dispatch and verify all eight primary CI jobs plus security/dependency checks on the final PR commit; after merge, repeat for the resulting `main` commit. The PR and audit handoff record the final commit and run URLs. Passing hosted CPU tests does not establish a fresh physical-GPU run (`A27`) or a fresh source-bound external-host run (`A22`). Existing weekly Cargo/Actions Dependabot coverage and dynamic release/tag badges remain enabled.

## Audit round 06: terminal recovery and saved-render provenance

The round-06 baseline is published `v1.0.3`, commit `cb0da41ddd76bf3ab4d4dccc1991e42ea0bfa588`. The clean Linux baseline passed 185 tests with zero failures and one opt-in timing benchmark ignored. The previous audit PR was already merged before this review; its findings were not reopened without a fresh failing reproduction.

This repair adds 21 tests and strengthens the existing A22 live-evaluation assertions. After integrating the concurrent `v1.0.4` main update at `09a28718cbf49a1c9e35ac564536857231194905`, the Linux workspace run passed **213 tests, zero failures, and one ignored timing benchmark** using Rust `1.100.1` and the locked dependencies. The original 20 audit tests include regressions first run against the prior implementation and positive compatibility controls. One additional parameterized test verifies both prepared and result-declared UniformScalePad routes through QA, accepted review, and CBZ publication; the latter also preserves legacy evidence without identity fields. The owner's seven new tests remain enabled.

| Area | Reproduction and acceptance coverage |
| --- | --- |
| Installer terminal cleanup | Matching pending/committed and pending/rolled-back hard links, empty markerless cleanup residue, conflicting journal contents and terminal decisions, unknown-file preservation, terminal-marker retention, idempotent recovery, and a successful next transaction |
| Capability planning | Same bound reference set as job preparation; unrelated provisional records; limits of one, zero, and unknown; provisional planning before palette lock; missing/tampered active palette and changed/missing references preserve the previous plan |
| Spatial composition | Exact-page-sized PaletteSheet ingestion remains valid but cannot supply SmoothField; candidate bytes and project state are retained on rejection; RegionFlat and actual ColorProposal composition still work |
| Saved-render publication | Changed/missing/non-file host references, exact-byte restoration without recomposition, legacy palette-only rejection, unique legacy archived receipts, ambiguous legacy identities, explicit identity despite identical candidate bytes, scoped palette compatibility, and prepared/result-declared scale-and-pad transforms |
| Lock ownership | A deterministic duplicated-descriptor regression proves that guard drop must explicitly release the OS lock while another handle remains open; live-owner exclusion, retained lock-file identity, and later reuse remain required |

The updated A22 fixture rejects local publication for non-original receipts, partial attempts, and mismatched source/page requests. A supplied live bundle that fails validation is reported as `fail`; absent optional live evidence remains `pending_live_host`. Archived-only successful ingestion and starting an unrelated host job remain accepted. The legacy render evidence fields are omitted when absent so existing review hashes remain compatible; see [host render provenance](architecture.md#host-render-provenance).

An initial integrated build exhausted this audit runner's 20 GiB disk after multiple debug variants accumulated. Removing only the generated `target/` directory and rebuilding with `CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`, and `CARGO_PROFILE_TEST_DEBUG=0` resolved that environment failure. These environment settings omit debug-symbol/incremental storage; they do not disable assertions or change repository build profiles. Native GitHub Actions uses the normal checked-in workflow configuration.

The primary CI workflow runs all workspace test targets and doctests on Linux x64/arm64 and Windows x64/arm64. Lint, tests and packaging report their results independently following toolchain setup. Each successful build also imports a bundled sample and checks cast status with the staged binary. Verify the push runs on the exact commit. A manual CI run can diagnose a failure but cannot supply release artifacts.

Windows x64 CI exercises Authenticode with a disposable certificate and a temporary PE fixture. Importing a self-signed certificate into the current user's root store can prompt for consent on a hosted runner. The signer uses temporary machine-root trust for the exact certificate, verifies the timestamped signature, and removes its trust entry and private key. The release environment provides the publisher credentials for the verified release binaries. [Microsoft's guidance for noninteractive signing](https://github.com/microsoft/PowerToys/blob/d24f6b4046f73da91b34cf7627084f4103660bfc/.github/skills/ui-tests-local-vm/references/shell-extensions-and-signing.md)

At the 2026-11-29 dependency check, all 22 direct external locked crates matched the latest stable [crates.io](https://crates.io) metadata and none was yanked. The only lockfile change for this repair is the existing `colorizer-host` sibling dependency added to `colorizer-review`. Existing weekly Cargo/Actions Dependabot coverage and dynamic tag/release badges remain in place.

The hardware and live-provider evidence boundaries below still apply: hosted CPU fallback and synthetic host exchange tests do not establish physical GPU parity or a fresh external provider run.

## Audit round 05: workspace integrity and edge cases

The round-05 audit starts from commit `46159d2429954bc42c0ecbf148a34385f44ae95a`. Its clean Linux baseline passed 150 tests, with zero failures and one opt-in timing benchmark ignored. The changes add 30 regression tests across host admission, installer recovery, PDF geometry, workspace transactions, review locking, and the actual CLI. The current audit uses Rust `1.100.1` and the locked dependency graph, including `zip 9.9.0`.

The integrated Linux audit run passed 180 tests with zero failures and the same one ignored timing benchmark. Formatting, Clippy with warnings denied, Rustdoc with warnings denied, static verification, dependency reporting, and license reporting also passed. Baseline-only copies of the regression fixtures reproduced the rejected-result, reference, PDF, path, explicit-export, partial-write, repair/retry, and installer failures before the fixes were accepted. Those temporary baseline fixtures are not part of the product.

| Area | Reproduction and acceptance coverage |
| --- | --- |
| Workspace artifacts | Later-page compose/mask failures, rejected palette/review writes, failed repair rounds, corrected mask retry, process-interruption recovery, and foreign-workspace lock rejection |
| Host exchange | Partial results remain ineligible; the same attempt can later succeed; changed, missing, or non-file references fail without spending attempts or replacing accepted receipts |
| PDF | Per-page `/UserUnit`, physical crop/media coordinates, all rotations, negative origins, direct/indirect/null values, malformed and non-finite values, raster budgets, exact round-trip pixels, and version-2 compatibility/reimport guards |
| IO and CLI | Folder aliases, explicit PDF/CBZ export with unconventional filenames, and format-aware package verification |
| Installer | Missing/relative/symlinked state directories cannot chmod unrelated paths; uninstall recovers an interrupted update without the original source bundle and preserves user notes |

The primary CI matrix runs the tests without changed-path filters on Linux x64/arm64 and Windows x64/arm64. For the latest PR head, verify formatting, Clippy and Rustdoc with warnings denied, `xtask verify`, dependency and license reports, offline acceptance, test packaging, and the security and dependency workflows.

The A35 probe installs all six bundled skills in a fresh target for each of the 18 formats. The developer evaluator runs the installer in-process with a private lock directory allocated alongside each fresh target. CI runs the staged evaluator with a regular file as the caller’s state path, then checks that the file still holds its original contents. Native target tests check that a writable profile stays empty. CI also checks every case ID and status against the summary counts.

The audit Linux runner's `doctor --json` reported CPU fallback because no hardware DX12/Vulkan GPU was available. Offline acceptance had 37 passing cases, one `pending_hardware` case (`A27`), and one `pending_live_host` case (`A22`). Hosted CPU CI and synthetic host fixtures do not verify physical GPU execution or a live host route. The Windows, GPU, and live-host results below are historical; the procedures in the next two sections do not record new runs.

## Opt-in GPU workstation check

On a workstation with a physical DX12 or Vulkan GPU, run these commands from the matching source checkout in PowerShell 7. Use the verified release binary in `bin/` (omit `.exe` on Linux):

```powershell
& ./bin/numera-comic-colorizer.exe doctor --json
cargo test --locked -p colorizer-gpu --test parity -- --nocapture
cargo run --locked -p xtask -- evaluate --offline --device gpu
```

Check `compute.backend`, `compute.adapter`, and `compute.fallback_reason` in `doctor`. In the test output, record the hardware adapter, backend, and driver for each parity run. Count a backend as verified only if the test ran on that physical GPU and passed. A passing CPU fallback or software adapter does not verify hardware parity. A27 must run tiled RGBA8 and RGBA16 composition on a physical discrete or integrated GPU. Record the backend for both runs. Alpha and protected values must match exactly. Editable RGB samples may differ by at most one least-significant bit.

## Opt-in source-bound live-host smoke

On separate attempts, check that an undeclared size mismatch and a nonuniform scale ratio greater than `1.01` both go to quarantine. Neither may replace an accepted candidate.

1. Import a page you have permission to send to the chosen host. To check PNG mask overrides, build the initial masks, then run `masks revise --project <path> --page <id> --override <file>` using the [PNG override example](../skills/numera-comic-colorizer/references/preservation.md) with the correct page dimensions. Inspect the resulting mask and confirm the manifest stays below 16 MiB.
2. Prepare a full-page, source-bound job with `jobs prepare --project <path> --capabilities <path> --mode smooth-field`. Add `--target-size <WIDTHxHEIGHT>` if you are testing a known fixed-size preset. Record submission intent with `jobs begin-attempt` before calling the host. Use the current source and references bound to that job.
3. Save the host's original output bytes under `work/`. Record their SHA-256 in the job result with `is_original: true`. Use `declared_transform` to report a verified `UniformScalePad` when the request does not declare that mapping. Ingest the successful result, and keep the source digest and attempt receipt. Do not substitute a preview or re-encoded file.
4. Run `compose --project <path> --mode smooth-field`, then run QA and visual review before exporting losslessly. Compare the approved render with the source at native resolution: exact width and height, no changes to protected pixels, and no redrawn line art, textures, screentones, hatching, or object shapes.
5. Write a manifest beside the project folder. Set `project_dir` to that folder and `package` to the exported file or folder, both relative to the manifest. For a page at `Book/work/rendered/p00001.png` and an export at `Book.cbz`, use `"project_dir": "Book"`, `"package": "Book.cbz"` and `"path": "rendered/p00001.png"`. The evaluator opens `work/` inside the project. Include one `artifacts` entry per rendered page with its path, `sha256`, `width` and `height`.
6. Run the evaluator below. Check `local_export` and `host_ingestion` separately. Live `A22` requires `host_attested_ingestion`. That result confirms the recorded exchange without authenticating the provider. Redact credentials, authorization headers and credentialed URLs before sharing evidence.

### Run the evaluator locally

Run `cargo run --locked -p xtask -- evaluate --live-results <manifest>` from a matching checkout when local builds are permitted.

On Linux x64, use the short-lived `colorizer-live-evaluator-linux-x64` artifact from a successful CI run on the same commit. Confirm the run's `head_sha` matches the checkout and compare the ZIP's SHA-256 with the artifact digest from GitHub before extracting it. The developer evaluator uses the matching checkout's fixture data. Keep the chapter, manifest, and review evidence on the machine running the evaluator.

```bash
chmod +x ./xtask
./xtask evaluate --workspace-root "/path/to/checkout" --live-results "/path/to/manifest.json"
```

## Screentone regression

The bundled 72 × 32 correspondence page exercises shallow luminance changes inside three colored regions. The v1.2.0 render matched the expected RGBA8 samples, yet QA reported 6.82% energy drift against its 5% limit. The expected and measured gradients now use the same sRGB sample depth. The regression suite checks RGBA8, RGBA16 and deliberately flattened tones. The portable archive check also runs strict page QA on this native fixture.

## Calibrating color before a batch

Choose representative pages that cover the chapter's lighting, materials, and editorial boundaries. Compose a
pilot at native size. Compare the actual render beside its canonical source and an approved color example. Use
the user's target reference or the closest comparable official color publication. If a reference leaves a
material or lighting decision uncertain, record that uncertainty before applying it to other pages.

Match reference and rendered crops for each important material. Record its base color, highlights, and shadows
under the relevant light. Check faces, costumes, props, and backgrounds together so each panel reads as one
scene. Judge the native render and use its visual verdict alongside the machine report before starting the batch.

Inspect solid white or gray patches inside illustrated areas against the source and the reference. If a detected
paper or lettering region covers real artwork, use a reviewed, source-bound mask correction. Keep genuine bare
paper, printed glyphs and their edges, and original ink protected. Recompose and recheck color coverage, contrast,
and continuity before expanding the batch.

## Reviewing translated editions

Import each edition from its own source. Preserve its reading direction, page order, crop and spread geometry.
Keep its cover, credits and other extras in order when they are part of the delivery.

- Check any suggested registration against the edition's source geometry. Compare the actual native render and
  the decoded export with that source at matching coordinates and scale. Use `qa package` on the file you deliver.
- Inspect lettering, sound effects, balloon edges and marks at native resolution. A color donor from another
  edition can leave faint duplicate lettering even when the artwork lines up.
- On sparse panels, check where subject material meets bare paper and keep the surrounding paper clear. Compare
  pale costume fabric with the source to confirm that its screen dots and shading remain visible.
- When they appear in the edition, use matched crops from real pages to check eyes, pale fabric, lettering edges
  and areas guided by color points. Compare small accents such as iris color with the approved palette and exact
  appearance reference. Check character identity and appearance in the full panel.

## Historical Windows workstation checks

The integrated workspace run on Windows 11 x64 with Rust `1.100.1` (`2026-11-28`) passed every local check on the locked dependency graph.

| Check | Command | Result |
| --- | --- | --- |
| Format | `cargo fmt --all --check` | Exit 0 |
| Lint | `cargo clippy --workspace --all-targets --locked -- -D warnings` | Exit 0, zero warnings |
| Rustdoc | `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked` | Exit 0, zero warnings |
| Tests | `cargo test --workspace --locked` | Exit 0: 137 passed, 0 failed, 1 ignored (opt-in debug timing harness) |
| Policy | `cargo deny --locked check` | Exit 0: advisories, bans, licenses, and sources passed |
| Advisories | `cargo audit --no-fetch` | Exit 0: zero vulnerabilities |
| Static verify | `cargo run --locked -p xtask -- verify` | Exit 0: 5 manifests (`1.0.2`), 9 schemas, exchange pack, QA policy, signing metadata, 4-target graphs, 116 Rust files |
| Offline acceptance | `cargo run --locked -p xtask -- evaluate --offline` | Exit 0: 38 passing probes, 1 pending live host (`A22`) |
| Live-bound acceptance | `cargo run --locked -p xtask -- evaluate --live-results <bundle>` | Requires persisted source-bound host-original ingestion (`host_ingestion: host_attested_ingestion`); pure offline projects remain `pending_live_host` |
| Static security scan | `Semgrep 1.184.0` on modified and security-sensitive Rust files | Zero findings |

| Crate | Passed | Coverage note |
| --- | ---: | --- |
| `colorizer-ir` | 17/17 | Shared contracts, `PdfTransform.crop_box`, `ChapterMetadata`, `mask_digest` with optional automatic-protection provenance, atomic journal, and job-scoped recovery |
| `colorcore-rs` | 14/14 | Linear-light `compose-v2`, multi-scale local source-shading preservation (`32`/`64`/`128` overlapping windows), allowed-variation controls, bounded horizontal-strip `ComposeBudget` parity, scene lighting, and property tests |
| `colorizer-gpu` | 3/3 | Multi-tile RGBA8 and RGBA16 parity passed on both DX12 (`32.0.16.2124`) and Vulkan (`NVIDIA 621.24`) on an NVIDIA GeForce RTX 4070 Ti (1 opt-in benchmark ignored by default) |
| `colorizer-vision` | 16/16 | Semantic region preservation, iterative unreviewed false-positive unprotection with `auto_p_relpath` provenance, locked confirmed/manual protection, large empty balloon uncertainty, reference crops, and correspondence checks |
| `colorizer-io` | 24/24 | Direct and inherited PDF `CropBox` geometry across DPI/rotation/origin matrices, crop and matrix tamper rejection, `ComicInfo.xml` chapter metadata import/export across CBZ/CBR/folder, mixed-format archive rejection, OS-locked import recovery, real RAR4/RAR5 CBR extraction, and all 5 export quality tiers |
| `colorizer-host` | 18/18 | Actual canonical-byte SHA-256 checks in `begin_attempt` and `ingest_result` (overwritten, missing, unreadable, and restored sources), offline exchange contract, multi-job recovery scoping, stale-context rejection and quarantine, admitted retry promotion, and partial candidate persistence |
| `colorizer-review` | 13/13 | All 15 QA defect codes, local source-shading erasure export-blocking regression, `compose-v2` algorithm version binding, `auto_p` digest binding, mirror-symmetric ink contrast, gray-detail erasure rejection, two-scene lighting parity, review packs, artifact-bound ledger, and A37 |
| `colorizer-install` | 10/10 | Disjoint README quickstart layout, overlap guard, transactional install/update/uninstall/rollback, private state lock directory, and Revayat Comic coexistence |
| `numera-comic-colorizer-cli` | 16/16 | 5 unit tests plus 11 binary integration tests across `import --reading-direction`, durable search and repair round receipts (`references ingest --record-search-round` and `qa repair`/`qa check`), workflow, export quality tiers, resume, A22, A35, A36, and A37 |
| `xtask` | 6/6 | Separated local-export vs source-bound host-original ingestion checks in `evaluate` (preventing zero-job offline A22 promotion), tag-bound release workflow checks, package version and source-SHA provenance tests, target mapping, and workspace verification |

The current repository has 13 Draft 2020-12 JSON schemas, 15 QA defect codes, 13 host manifests and four marketplace indexes. `xtask verify` checks each index against the workspace version and scans the inventory for forbidden identifiers.

The GPU parity fixture used an 8 KiB tile budget. CPU and GPU preserved protected samples exactly in RGBA8 and RGBA16. Editable samples differed by at most one least-significant bit. See [performance](performance.md) for the separate debug timing run.

## GitHub Actions CI and security workflows

[The Semgrep workflow](https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill/actions/workflows/semgrep.yml) pins `semgrep/semgrep:1.190.0@sha256:7addb2e70ff1a67e571b3b5ace219c6148b3cb0ba533008a6e1cf5d6ef164402`. The digest identifies the multi-architecture OCI manifest index published for that tag (verified against Docker Hub on 2026-12-22).

To refresh the pin, query the [Docker Hub tag metadata](https://hub.docker.com/v2/repositories/semgrep/semgrep/tags/1.190.0) for the intended version. Use the top-level index digest, not an individual platform digest. Update the tag and digest together, then confirm that Semgrep CI, including SARIF upload, passes on the updated commit.

Commit `3d17df1f3cd9172f877cdcd38e95e8f2a18a78b3` on `main` passed all 17 check runs on `2026-11-28` with zero open Code Scanning alerts:

| Workflow | Check | Result |
| --- | --- | --- |
| `CI` (run `46096030644`) | Repository hygiene (pure Rust), Format/Clippy/Rustdoc, Schema/Manifest/Signing Integrity, Offline acceptance matrix (A01-A39), Rust workspace (`linux-x64`, `linux-arm64`, `windows-x64`, `windows-arm64`) | 8/8 `success` |
| `Dependency Audit` (run `46096030858`) | RustSec vulnerability audit (`cargo-audit 0.23.0`), License and ban policy audit (`cargo-deny 0.22.2`) | 2/2 `success` |
| `Gitleaks` (run `46096030655`) | `Gitleaks secret scan` on push (never skipped) | `success` |
| `Semgrep` (run `46096030649`) | `Semgrep SAST (Rust & Workflows)` with SARIF upload | `success` (0 open alerts) |
| `CodeQL` (run `46096030685`) | `Analyze (rust)`, `Analyze (actions)` (`extended` query suite) | 2/2 `success` |
| `Dependabot` (runs `46096035485`, `46096036189`) | `.github/dependabot.yml` config validation plus Cargo and Actions updates | `success` |

Repository configurations for CodeRabbit (`.coderabbit.yaml`), Socket Security (`socket.yml`), PR dependency review (`.github/workflows/dependency-review.yml`), and `.github/FUNDING.yml` are tracked in the repository. GitHub Secret Scanning, Push Protection, Dependabot alerts and security updates, Private Vulnerability Reporting, and `delete_branch_on_merge` are enabled on the repository.

## Signed `v1.0` four-target release

Tag `v1.0` (`3d17df1f3cd9172f877cdcd38e95e8f2a18a78b3`) completed Release workflow run `46097097676` (5/5 jobs `success`) and tag-push Gitleaks run `46097097624` (`success`) on `2026-11-28`.

The protected `numera-signing` environment signed all four 64-bit platform archives and `SHA256SUMS` with RSA-3072 SHA-256 detached signatures and published 17 assets to release `v1.0`:

- `numera-comic-colorizer-1.0-windows-x64.zip` (`9,108,385` bytes) + `.sha256` + `.sig`
- `numera-comic-colorizer-1.0-windows-arm64.zip` (`8,203,676` bytes) + `.sha256` + `.sig`
- `numera-comic-colorizer-1.0-linux-x64.zip` (`8,665,024` bytes) + `.sha256` + `.sig`
- `numera-comic-colorizer-1.0-linux-arm64.zip` (`7,917,306` bytes) + `.sha256` + `.sig`
- `SHA256SUMS`, `SHA256SUMS.sig`, `publisher-key.pem`, `publisher-cert.pem`, and `publisher.json`

Local verification downloaded the `windows-x64` release archive and signatures into a temporary folder, confirmed `publisher-key.pem` matched tracked `docs/signing/publisher.json`, verified `SHA256SUMS.sig` and `numera-comic-colorizer-1.0-windows-x64.zip.sig` with `openssl dgst -sha256 -verify` (`Verified OK`), confirmed a 1-byte tampered copy failed verification, matched SHA-256 `b90fee37bfad4d86b3be9d8849b4f0aff92c759c62d11c1fbe2d90bbb66b1d23`, and installed the single canonical executable at `bin/numera-comic-colorizer.exe` (SHA-256 `cda3ddbfc2831702e8dde7d31ea8b8356b317f6f81a7097bee6b0e9132df654d`).

## Release source checks for `v1.0.1` and later

Dispatch the release workflow from an existing `vMAJOR.MINOR.PATCH` tag on `main`. Prerelease suffixes are allowed. The workflow checks the workspace and plugin versions at that commit, requires the tag's Gitleaks push job to pass, and reuses binaries from a successful eight-job push CI run on the exact SHA. It prefers the latest matching `main` run and accepts a matching tag run only when no `main` run exists. A failed or pending run on either ref blocks signing. Both pushes require measured coverage and Gitleaks. The tag must pass CI even when main supplies the binaries. Missing Dependency Audit or Semgrep results on main also block signing. Filter the Actions runs by commit and push event, then inspect the latest run on main for each required job. Rerun the failed push workflow after resolving the cause. The protected `numera-signing` jobs re-fetch the tag, sign the Windows executables, four platform ZIPs and two plugin ZIPs, verify checksums and signatures, and create GitHub provenance attestations. Replacing assets requires an explicit manual choice. The `v1.0` results above predate this workflow. [Release workflow](https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill/actions/workflows/release.yml)

## Canonical binary and T12 end-to-end verification

`bin/numera-comic-colorizer.exe doctor --json` reported `ok: true`, `schema_version: 1`, `network: false`, all seven codecs (`PNG`, `JPEG`, `WebP`, `TIFF`, `CBZ`, `CBR`, `PDF`), and hardware compute `Dx12` on `NVIDIA GeForce RTX 4070 Ti` with `fallback_reason: null`.

Live optional host check (`Numera-Gen-mcp`, connection `default`):

- `cx/gpt-6.2-sol` `generate_image` produced a verified `1536x1024` monochrome manga page (`output_id: e0707794-f03e-45d4-a88f-59fcd72bb279`, SHA-256 `4fb063f68ee554fb040b281c3236b556d4345345fcfa42a5ed8b00901b46d57b`); its `edit_image` endpoint returned upstream HTTP 400 (`upstream_terminal: failed`), confirming no silent retry or provider switch.
- `openai/gpt-image-2.6-sunburst` `edit_image` colorized `e0707794-f03e-45d4-a88f-59fcd72bb279` at exact `1536x1024` with zero deviations (`output_id: 6ed36116-cde7-4fb5-9b8b-9614183b6129`, SHA-256 `045d80451f3ad4bd29f089ff6933629885a0aedc02b6fc7f10f4b3f0d0163db3`, `1,518,197` bytes, `verified: true`).
- On the untouched `1536x1024` live edit output, `bin/numera-comic-colorizer.exe jobs ingest` quarantined `is_original: false` (`quarantined`) and accepted `is_original: true` (`candidate_ready`) with exact digest verification, proving `A22` on real live host bytes. Composing the vivid live candidate against a single-swatch test bible preserved zero changed protected pixels while QA caught real `PALETTE_DRIFT` and `CROP_ALIGNMENT_FAILED` defects.
- Real CBR archives (WinRAR 7.23 RAR5, magic `526172211a070100`, and spec-compliant RAR4 store method `0x30`, magic `526172211a0700`) imported byte-for-byte on `bin/numera-comic-colorizer.exe` and in `colorizer-io/tests/cbr_rar.rs` without external `unrar`.

The signed `bin/numera-comic-colorizer.exe` binary then ran end to end on a two-page test chapter combining a colored cover (`p00001`, `128x128`) and a downscaled version of the generated manga page (`p00002`, `640x426`):

- `import`, `references discover`, `palette propose`, `palette lock`, `masks build` (`1,531` regions), `masks revise`, `plan`, `jobs prepare`, `jobs begin-attempt`, and `jobs ingest` (`candidate_ready`) all passed.
- `compose --device gpu --mode smooth-field` ran on `NVIDIA GeForce RTX 4070 Ti` (`Dx12`) in `769 ms` with `fallback_reason: null` and `protected_changed_pixels: 0`.
- `qa check` passed on both pages (`hard_gate_failures: 0`, `protected_changed_pixels: 0`), and `qa verify-review` recorded `2` artifact-bound review entries.
- `export` and `qa package` passed across every quality tier and format:

| Output | Quality | Size (bytes) | `lossless_verified` |
| --- | --- | ---: | --- |
| `chapter-lossless.cbz` | `lossless` (default) | 378,180 | `true` |
| `chapter-high.cbz` | `high` | 81,118 | `false` |
| `chapter-medium.cbz` | `medium` | 58,666 | `false` |
| `chapter-low.cbz` | `low` | 47,658 | `false` |
| `chapter-very-low.cbz` | `very-low` | 40,264 | `false` |
| `chapter-png` | `lossless` | 377,950 | `true` |
| `chapter-lossless.pdf` | `lossless` | 225,251 | `true` |
| `chapter-medium.pdf` | `medium` | 59,800 | `false` |

- Misspelled `--quality loseless` failed with exit code `2` (`error: invalid value 'loseless' for '--quality <QUALITY>'`).
- `cargo run --locked -p xtask -- evaluate --live-results <bundle>` passed with `counts: {"pass": 39}` (`A22` `pass` and `live.status: "pass"`).
- Structured UTC logs (`work/logs/run.log` and `work/logs/run.jsonl`, 29 lines each) recorded `[YYYY-MM-DD HH:mm:ss UTC]` entries with zero secret leakage.

## Lockfile and projection verifier follow-up

The lockfile moves [indexmap](https://docs.rs/indexmap/2.15.0/indexmap/) to 2.15.0 and [wide](https://docs.rs/wide/1.8.0/wide/) to 1.8.0. The resolved graph drops safe_arch. Check all four native dependency trees and rerun audit and deny whenever this graph changes.

This earlier check used the [5.2.0 Linux archive](https://github.com/erkamyaman/rust-anything/releases/tag/v5.2.0) and its SHA-256. Running `bash .github/scripts/check-guide-projection-port.sh` passed 608 exact cases, all 6 reference lines, 4 assertions and 42 fresh plus 50 perturbed inputs (seed 478929820). The number of fresh cases varies by seed.

Versions [5.3.0](https://github.com/erkamyaman/rust-anything/releases/tag/v5.3.0), [5.3.1](https://github.com/erkamyaman/rust-anything/releases/tag/v5.3.1) and [6.0.0](https://github.com/erkamyaman/rust-anything/releases/tag/v6.0.0) matched the recorded outputs but failed the size gate. They counted 11 files in the local colorcore-rs dependency alongside the bridge, totaling 1,486 Rust lines for a 6-line reference. Keep the full gate intact and repeat the complete check before changing the pin.

The [6.3.0 check on 098bf3d](https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill/actions/runs/51054429649/job/157634484500) matched all 608 cases, covered all six Python lines, passed four assertions and matched 41 fresh and 50 perturbed inputs. Its size check counted 1,617 Rust lines, including 1,597 lines in the local dependency. Version 1.6.1 keeps 5.2.0 so the full comparison, including the production library and all assertions, remains a release requirement. Recheck the size rule before upgrading.

A local check of [rust-anything 6.5.0](https://github.com/erkamyaman/rust-anything/releases/tag/v6.5.0) against `colorcore-rs` found two separate blockers, so `.github/scripts/check-guide-projection-port.sh` stays pinned at `5.2.0` with no waivers. First, `proved_dependencies` (with a `tests/guide_projection.rs::matches_attenuation_limits` evidence test) rejected `colorcore-rs` because `rust/colorcore-rs/tests/preservation.rs` uses two `#[path = "support/..."]` module attributes (lines 480 and 482). Second, `record` now generates 9 arbitrary-precision Python integer boundary inputs beyond `i64` (`9223372036854775808`, `-9223372036854775809`, `18446744073709551616`) while the generated PyO3 bridge still accepts `i64`, giving `707/716` exact matches and `9` `OverflowError` mismatches. With a `known-diffs.jsonl` entry (`int-beyond-i64`), `diff` exited `0` and held-out checks matched (`41` fresh, `44` boundary, `50` perturbed), but `gate` failed `accepted diffs` without `--accept-known-diffs 1`. Revisit the pin only after `rust-anything` handles Python `int` inputs without requiring an `i64` overflow waiver, or after explicit owner approval to add `--accept-known-diffs 1` and move the `preservation.rs` helpers into `tests/support/mod.rs`.

During the `v1.7.0` follow-up pass, `rust/numera-comic-colorizer-cli/tests/export_resume.rs` (`795` lines) was split into `export_resume.rs` (`442` lines, `7` tests) and `export_acceptance.rs` (`364` lines, `3` tests) so every Rust file remains below the `800`-line limit (`785` max). Both test targets passed under the guarded runner. An offline end-to-end check on the signed `bin/numera-comic-colorizer.exe` (`1.7.0`) binary ran `import`, `references discover`, `palette propose`/`lock`, `masks build`/`inspect`/`revise`, `compose --device gpu` (`fallback_reason: null`, `protected_changed_pixels: 0`), `qa check`, `qa review-pack`, `qa verify-review` (`2` artifact-bound review entries with `ordered_digest` and `colored_passthrough` bindings), and `export` plus `qa package` across `png-dir` (`5,533` bytes), `cbz` (`5,763` bytes), and `pdf` (`6,000` bytes), each returning `lossless_verified: true`.
