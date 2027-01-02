<div align="center">

<img src="assets/Logo.png" width="240" alt="Numera Comic Colorizer logo">

# Numera Comic Colorizer Skill

Colorize manga, manhwa, manhua, and comics while preserving the original ink, text, and screentones.

[![CI status](https://img.shields.io/github/actions/workflow/status/KiaroSama/Numera-Comic-Colorizer-Skill/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill/actions/workflows/ci.yml)
[![Workspace line coverage](https://kiarosama.github.io/Numera-Comic-Colorizer-Skill/coverage.svg)](https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill/actions/workflows/coverage.yml?query=branch%3Amain)
[![Gitleaks](https://img.shields.io/github/actions/workflow/status/KiaroSama/Numera-Comic-Colorizer-Skill/gitleaks.yml?branch=main&event=push&style=flat-square&label=Gitleaks)](https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill/actions/workflows/gitleaks.yml?query=event%3Apush)
[![License](https://img.shields.io/github/license/KiaroSama/Numera-Comic-Colorizer-Skill?style=flat-square&color=2563eb)](LICENSE)
[![Latest release tag](https://img.shields.io/github/v/release/KiaroSama/Numera-Comic-Colorizer-Skill?display_name=tag&sort=date&style=flat-square&color=ea580c&label=tag)](https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill/tags)
[![Latest release](https://img.shields.io/github/v/release/KiaroSama/Numera-Comic-Colorizer-Skill?display_name=tag&sort=date&style=flat-square&color=dc2626&label=release)](https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill/releases)
[![Pinned Rust toolchain](https://img.shields.io/badge/dynamic/toml?url=https%3A%2F%2Fraw.githubusercontent.com%2FKiaroSama%2FNumera-Comic-Colorizer-Skill%2Fmain%2Frust-toolchain.toml&query=%24.toolchain.channel&label=Rust&style=flat-square&color=8b5cf6)](rust-toolchain.toml)
[![Windows and Linux, x64 and arm64](https://img.shields.io/badge/platform-Linux%20%7C%20Windows%20%28x64%20%7C%20arm64%29-0891b2?style=flat-square)](#install)
[![Eighteen skill layouts and portable CLI](https://img.shields.io/badge/install-18%20skill%20layouts%20%7C%20portable%20CLI-4f46e5?style=flat-square)](#install)
[![English documentation](https://img.shields.io/badge/docs-English-0284c7?style=flat-square)](docs/specification.md)
[![Repository size](https://img.shields.io/github/repo-size/KiaroSama/Numera-Comic-Colorizer-Skill?style=flat-square&color=ca8a04)](#workspace-layout)
[![Pure Rust and wgpu](https://img.shields.io/badge/runtime-pure%20Rust%20%7C%20wgpu-059669?style=flat-square)](#architecture)
[![Manga, manhwa, manhua, and comics](https://img.shields.io/badge/scope-manga%20%7C%20manhwa%20%7C%20manhua%20%7C%20comics-e11d48?style=flat-square)](#overview)
[![Six stages and seven roles](https://img.shields.io/badge/workflow-6%20stages%20%7C%207%20roles-7c3aed?style=flat-square)](skills/numera-comic-colorizer/references/multi-agent-workflow.md)
[![Signed release archives](https://img.shields.io/badge/releases-signed%20archives-b45309?style=flat-square)](#releases-and-tags)
[![Support donations](https://img.shields.io/badge/Support-donations-d04a9a?style=flat-square)](#donate)

</div>

## Overview

Import a manga, manhwa, manhua, or comic chapter, identify the character colors and areas that may change, then compose the colors over the original pages. The CLI keeps the source bytes and decoded pages intact. Each colorized page must keep the source's exact pixel dimensions (`width x height`), without resizing, cropping, or distorting its aspect ratio. Apply color only. Leave the source line art, textures, screentones, hatching, and object shapes untouched; never redraw or restyle them. The CLI checks protected pixels against the original and blocks final export if required machine checks or visual reviews fail.

The Rust CLI runs offline. It can use local color proposals or files returned by an image tool available to your agent host. Only the host makes external calls. The CLI does not need credentials or a specific provider. See the [skill](skills/numera-comic-colorizer/SKILL.md) for the review and delivery workflow.

Version 1.7.0 updates the Rust toolchain to `1.101.0`, moves `rars` to `0.13.7` (removing the unmaintained Windows `chrono` dependency), bundles four native editorial writing skills (`persian`, `persian-writing`, `avoid-ai-writing`, and `ux-writing`) with zero external dependency, applies pure-Rust and GPU tile-reuse optimizations with bit-exact output parity, and merges the alpha, mask, and QA hardening fixes from PRs `#51` through `#66`. See the [verification guide](docs/verification.md#release-170).

## Install

Download the signed ZIP for your platform from the [latest GitHub release](https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill/releases/latest). The platform packages include the native colorization pair and one executable; new complete packages also include the four writing guides described below.

| Platform | Archive suffix | Executable |
| --- | --- | --- |
| Windows x64 | `windows-x64.zip` | `bin/numera-comic-colorizer.exe` |
| Windows arm64 | `windows-arm64.zip` | `bin/numera-comic-colorizer.exe` |
| Linux x64 | `linux-x64.zip` | `bin/numera-comic-colorizer` |
| Linux arm64 | `linux-arm64.zip` | `bin/numera-comic-colorizer` |

[Verify the ZIP](#releases-and-tags) before extracting it. A portable release does not require Rust or Cargo. On Linux, call `./bin/numera-comic-colorizer` from the extracted directory.

Already have the matching CLI? The release also includes two signed plugin downloads. Choose `plugin-portable.zip` for the host loaders and marketplace catalogs, or `plugin-antigravity.zip` for a standalone Antigravity import. These suffixes follow the project name and version. Both archives omit the binary.

| Plugin format | Manifest |
| --- | --- |
| Agent Plugins | [`plugin.json`](plugin.json) |
| Claude Code and Factory Droid | [`.claude-plugin/plugin.json`](.claude-plugin/plugin.json) |
| Codex | [`.codex-plugin/plugin.json`](.codex-plugin/plugin.json) |
| Cursor | [`.cursor-plugin/plugin.json`](.cursor-plugin/plugin.json) and [marketplace](.cursor-plugin/marketplace.json) |
| Antigravity | [`.antigravity-plugin/plugin.json`](.antigravity-plugin/plugin.json) |
| GitHub Copilot | [`.copilot-plugin/plugin.json`](.copilot-plugin/plugin.json) |
| Hermes Agent | [`.hermes-plugin/plugin.yaml`](.hermes-plugin/plugin.yaml) |
| Devin CLI | [`.devin-plugin/plugin.json`](.devin-plugin/plugin.json) |
| Kimi Code | [`.kimi-plugin/plugin.json`](.kimi-plugin/plugin.json) |
| Muse | [`.muse-plugin/plugin.json`](.muse-plugin/plugin.json) |
| Gemini CLI | [`gemini-extension.json`](gemini-extension.json) |
| Qwen Code | [`qwen-extension.json`](qwen-extension.json) |
| Cline, Mistral Vibe and Nanobot | [Agent Plugins setup](docs/plugin-installation.md#cline-mistral-vibe-and-nanobot) |
| Grok Build, Kiro and OpenClaw | [`plugin.json`](plugin.json) and [Kiro instructions](dev.kiro/INSTRUCTIONS.md) |
| Pi | [`package.json`](package.json) |
| OpenCode | [workspace settings](.opencode/opencode.json) or [plugin entry point](index.js) |

The [host installation guide](docs/plugin-installation.md) lists 22 clients. It covers native loaders, project directories and direct installation into an existing skills directory.

All skill layouts include both `numera-comic-colorizer` and `numera-comic-colorizer-character-sheets`. New complete bundles also include [persian](skills/persian/SKILL.md), [persian-writing](skills/persian-writing/SKILL.md), [avoid-ai-writing](skills/avoid-ai-writing/SKILL.md), and [ux-writing](skills/ux-writing/SKILL.md) with local MIT notices and inert guide data. Every authorized editorial translation or review loads all four before drafting and review; the colorizer itself only applies color and preserves existing lettering. Claude Code reads [`.claude-plugin/marketplace.json`](.claude-plugin/marketplace.json). The [Agent Plugins marketplace](.agents/plugins/marketplace.json) points to the same repository.

Hermes Agent reads the root `plugin.json` using its [Agent Plugins v1 adapter](https://hermes-agent.nousresearch.com/docs/developer-guide/plugins#portable-agent-plugins-v1-packages). Install and enable the skills, then use the signed CLI from the platform ZIP above.

```sh
hermes plugins install KiaroSama/Numera-Comic-Colorizer-Skill --no-enable
hermes plugins enable numera-comic-colorizer
```

In Hermes, use `skill_view` with `numera-comic-colorizer:numera-comic-colorizer` for colorization or `numera-comic-colorizer:numera-comic-colorizer-character-sheets` for cast sheets.

To install the skill through the Claude Code marketplace, run:

```sh
claude plugin marketplace add KiaroSama/Numera-Comic-Colorizer-Skill
claude plugin install numera-comic-colorizer@numera-comic-colorizer-skill
claude plugin details numera-comic-colorizer
```

The new complete marketplace packages install all six skills; historical packages contain the native pair. Download the signed platform ZIP separately for the CLI. For an older versionless Claude installation, [check both skill entries and upgrade](docs/plugin-installation.md). To check a project installation before writing files, run this command from the extracted platform directory on Linux.

```sh
./bin/numera-comic-colorizer install --source . --client codex --project /path/to/project --preview --json
```

Remove `--preview` to install. For a different location, replace `--client codex --project /path/to/project` with `--skills-dir /path/to/skills`. To prepare a whole plugin directory, use the following syntax.

```text
numera-comic-colorizer install --source <dir> --target <dir> --format <format> [--overwrite-modified] [--preview] [--json]
numera-comic-colorizer update --source <dir> --target <dir> --format <format> [--overwrite-modified] [--preview] [--json]
numera-comic-colorizer uninstall --target <dir> [--preview] [--json]
```

Choose a [plugin format](docs/plugin-installation.md#portable-installer), `skills-only` or `portable-binary`. Pass `--overwrite-modified` only if you intend to replace modified owned files. Keep one canonical runtime executable under `bin/`.

A preview checks the source and lists relative paths without changing the installation. It stops if a transaction needs recovery. Write operations recover an interrupted transaction before reading installed ownership, including an interruption during commit or rollback cleanup. Uninstall needs only the installation directory, including after an interrupted update. Conflicting recovery records or unrecognized files are retained for diagnosis instead of being discarded. Lock files use an absolute `LOCALAPPDATA` directory on Windows, or `XDG_STATE_HOME` / `HOME` on Linux. Empty or relative environment values are ignored, and symlinked selected paths are refused. If no valid state directory is available, the installer reports an error without changing an installation parent's permissions.

In PowerShell 7 (`pwsh`), extract the verified ZIP into `$BundleRoot`. Keep `$PluginRoot` outside the bundle. Run the executable directly from the bundle's `bin` directory.

```powershell
$BundleRoot = "$env:LOCALAPPDATA\Numera Comic Colorizer Bundle"
$PluginRoot = "$env:LOCALAPPDATA\Numera Comic Colorizer Plugins\Claude"
$ColorizerBin = Join-Path $BundleRoot 'bin\numera-comic-colorizer.exe'
& $ColorizerBin doctor
if ($LASTEXITCODE -ne 0) { throw 'Doctor failed.' }
& $ColorizerBin install --source $BundleRoot --target $PluginRoot --format claude-code
if ($LASTEXITCODE -ne 0) { throw 'Claude plugin installation failed.' }
```

## Usage

Run this in the same PowerShell session. Give `import --out` the project base directory. Import creates `work` inside it; later commands take the `project.json` file.

```powershell
$ProjectBase = "C:\Comics\Chapter 01 Color"
$ProjectFile = "$ProjectBase\work\project.json"
& $ColorizerBin import 'C:\Comics\Chapter 01.cbz' --out $ProjectBase
if ($LASTEXITCODE -ne 0) { throw 'Import failed.' }
& $ColorizerBin references discover --project $ProjectFile
if ($LASTEXITCODE -ne 0) { throw 'Reference discovery failed.' }
& $ColorizerBin status --project $ProjectFile --json
if ($LASTEXITCODE -ne 0) { throw 'Status failed.' }
```

| Command | Purpose |
| --- | --- |
| `doctor` | Check local prerequisites, codecs, and compute devices. |
| `import` | Import images, folders, comic archives, or PDF. Use `--reading-direction ltr` or `--reading-direction rtl` to override chapter metadata. |
| `cast scope`, `cast plan`, `cast register`, `cast approval-packet`, `cast human-approve`, `cast status` | Declare the cast, reuse measured angles, register the sheets and save the human's decision on the current packet. |
| `references discover`, `references ingest` | Find local evidence and verify staged references. Use `--record-search-round <CHARACTER[:STATE]> --search-round-id <ID>` with `ingest` to record a completed search. |
| `references correspondence-prepare`, `references correspondence-import` | Prepare an image packet for agent vision and stage its source-bound proposals for palette review. |
| `references character-import` | Stage explicit manual material crops and target labels. |
| `palette propose`, `palette lock`, `palette revise` | Manage versioned palettes and style decisions. |
| `masks build`, `masks inspect`, `masks revise` | Set and review the regions where colors may change. |
| `masks refine`, `masks import-detections`, `masks hints` | [Split editable flats, import uncertain detector geometry, and export interior color hints](docs/rust-colorization-toolkit.md). |
| `plan` | Select routes supported by the recorded host capabilities. |
| `jobs prepare`, `jobs begin-attempt`, `jobs ingest` | Prepare requests, record submission intent, and ingest local results. |
| `compose` | Apply approved color layers to the source. |
| `qa check`, `qa review-pack`, `qa verify-review`, `qa package` | Check pixels and review receipts, or reopen an export for verification. |
| `qa repair`, `repair plan`, `repair reopen --page <ID>` | Plan repairs for failed regions or explicitly reopen a reviewed page for fresh composition. `qa check` records a round after validating the new render. |
| `recolor` | Update only the work affected by a character-state palette revision. |
| `preview` | Save an explicitly unfinished PNG preview folder. |
| `private-proof` | Save an unfinished PDF for private review after cast approval. Use a new filename ending in `.proof.pdf`. |
| `storage-report` | Show how much space a chapter uses, accounting for shared files without deleting anything. |
| `estimate` | Estimate managed CPU and GPU buffers before composing a chapter. |
| `export` | Write a page folder, CBZ, or raster PDF after QA passes. Select compression with `--quality`. |
| `batch plan`, `batch merge`, `batch status` | Assign roles with `--assignments` and merge complete, current batches. See the [receipt format](skills/numera-comic-colorizer/references/parallel-workflow.md#batch-receipts). |
| `resume` | Recover committed state and reconcile pending work. |
| `status` | Inspect current project state. |
| `install` | Install portable CLI or skill assets. |
| `update` | Update owned assets. |
| `uninstall` | Remove owned assets. |

Use `--json` for structured output on stdout. A command execution error can return a JSON object with `ok: false`, `code` and `message` on stdout and a failing exit status. Parser and output-stream errors may leave no usable JSON, with diagnostics on stderr. Check the exit status and expected JSON structure before saving a new result or approval packet. Preserve existing reviewed files. `compose --device auto` prefers a supported hardware GPU and reports any CPU fallback. `--device gpu` requires a GPU. Use `doctor --device cpu` and `compose --device cpu` on machines without a GPU. Both skip adapter discovery. Use `doctor --device gpu` and `compose --device gpu` to require hardware for the linear composition kernel in both coloring modes. Import, mask generation, color-field construction, QA and encoding run on the CPU in either mode. Use `--budget-mib` on `compose` and `guide project` to limit managed buffers. Each command defaults to 512 MiB. See [memory accounting](docs/performance.md).

Use one still image for each page or host original. Split animated PNGs, animated WebPs and multipage TIFFs before submitting them. Numera reads JPEGs with separate component scans directly, including supported RGB images embedded in PDFs. [Check colors after an older import](docs/compatibility.md#still-images-and-chapter-metadata)

Save `ComicInfo.xml` as UTF-8. If you include an XML declaration, put it first and use XML 1.0. Fix a rejected sidecar and retry the same import.

CBZ import and export support ten `ComicInfo.xml` fields: `Title`, `Series`, `Number`, `Volume`, `Summary`, `Writer`, `Penciller`, `Colorist`, `LanguageISO`, and `Manga`. When exporting `ComicInfo.xml`, the CLI sets `PageCount` to the delivered page count and sets `BlackAndWhite=No`. It drops unsupported fields such as `Publisher` and XML comments. CBZ, CBR, and folder imports use `<Manga>YesAndRightToLeft</Manga>` to select right-to-left unless you pass `--reading-direction`. CBZ export writes `Manga` to reflect the chosen direction.

`references ingest` does not spend external search rounds on local cover crops or user-locked references. To count a completed external search, pass both `--record-search-round` and `--search-round-id`.

Before a palette is locked, `plan` provides a provisional capability route with no bound references. After locking, it verifies and counts the same palette-bound references as `jobs prepare`; unrelated reference-bank entries do not consume the host's limit. A palette-only host result supplies swatches, not a spatial page proposal. Use local `region-flat` composition or obtain an eligible page proposal for `smooth-field`.

`masks build` refuses to replace confirmed or manually added protection, even after an edit that only changed region labels. Use `masks revise` instead. Before protection review, you can remove false positives in untouched automatic protection by setting `allow_false_positive_removal: true` and giving a nonblank `--reason` or JSON `reason`. Keep the existing `r` labels for unchanged editable pixels.

For large pages, give `masks revise --override <file>` a JSON manifest with `width`, `height`, and a value for each of `p`, `e`, `u`, and `a`. Use `p_png`, `e_png`, `u_png`, or `a_png` in place of the corresponding inline array to stay under the 16 MiB JSON limit. Use non-symlink 8-bit grayscale PNGs at the exact page size. Relative paths resolve from the override JSON. To supply region labels, use `r_png` for IDs up to 255 or inline `r` for larger IDs. See the [PNG override example](skills/numera-comic-colorizer/references/preservation.md).

For fixed-size host output, pass `jobs prepare --target-size <WIDTHxHEIGHT>` if you know the preset in advance. The host can also provide a verified `UniformScalePad` mapping in the result's optional `declared_transform` field. Registration allows at most a `1.01` ratio between the two scales to account for pixel rounding. It maps the proposal back to `(page.width, page.height)` without resizing the source. The CLI quarantines undeclared size mismatches and nonuniform distortions beyond that tolerance.

When you reopen an older chapter, run `qa verify-review --project <path>` with the existing valid ledger. This records accepted, already-colored pages without asking for a render. Check `recovery.blocked_review_reasons` in `status` or `resume` if an approved page is missing. Restore the matching evidence first. If a JPEG imported by an older version looks too dark, [reimport the original in a new workspace](docs/compatibility.md#supported-formats) and review the corrected page.

Before `export`, run `qa check --fail-on-defects` for the built-in policy, or `qa check --policy <policy.json> --fail-on-defects` for the selected custom policy, then `qa verify-review`. Strict QA writes the complete page report and exits unsuccessfully if any page fails. Every explicit check without `--policy` selects the built-in policy. Repeat review after changing policies or recomposing. Run QA with the selected policy again before planning repairs. The planner verifies current evidence using the saved QA policy. A check without `--fail-on-defects` provides the report for repair planning. Run `qa package` on the exported container to verify delivery. It rechecks the current cast approval, page QA and visual review against the same locked project used to inspect the delivery. If the render has changed, repeat QA and review before exporting again. Treat previews as unfinished.

```text
export --project <path> --out <path> [--format png-dir|cbz|pdf] [--quality very-low|low|medium|high|lossless]
qa package --project <path> --package <path>
```

| `--quality` | Delivery encoding |
| --- | --- |
| `very-low` | JPEG quality 50 |
| `low` | JPEG quality 68 |
| `medium` | JPEG quality 82 |
| `high` | JPEG quality 92 |
| `lossless` (default) | Lossless PNG folder, CBZ, or Flate-compressed raster PDF |

The four JPEG levels use a pure Rust encoder and affect only the delivery files: `.jpg` pages in folders and CBZ, or `DCTDecode` raster streams in PDF. Export leaves `work/originals/` and `work/rendered/` untouched. The `png-dir` format option produces a `.jpg` page folder when you select a JPEG quality level. `preview` remains a lossless PNG folder and has no `--quality` flag.

Run `qa package` on the exact output. It detects the encoding and reopens the delivery. A lossless pass verifies exact pixel equality and reports `lossless_verified: true`. A JPEG pass checks page count, natural order, exact dimensions, valid decoding, and bounded RGB fidelity. It reports `lossless_verified: false`.

### Character sheets and approval

In your host, invoke `numera-comic-colorizer-character-sheets` to prepare six-view color references for each look in the chapter. Reuse verified views and request only missing angles. Show the actual registered PNGs before asking the human to approve the packet. Once a workspace has a cast roster, the CLI requires current acceptance for page coloring. The packet belongs to that imported workspace, so an approval from another edition does not carry over. [Character sheet workflow](skills/numera-comic-colorizer-character-sheets/SKILL.md)

With supplied character artwork, the agent inspects the actual page and reference images, proposes the appearance and material for each editable label, and records ambiguity. The local CLI verifies the returned mapping against current evidence before palette approval. An explicit manual import is available when assignments are known. [Reference workflow](skills/numera-comic-colorizer/references/reference-research.md#supplied-character-artwork) · [Replayable correspondence example](examples/character-correspondence/) · [Live acceptance](docs/character-correspondence-acceptance.md) · [Manual material manifest](examples/character-references/materials.json)

For pages shared by two language editions, register a color proposal against each original with `guide project`. [Paired-edition guides](docs/paired-edition-guides.md)

### Reopen a delivery

Choose a `.cbz` or `.pdf` filename if you plan to import the result again. An explicit `export --format` accepts a custom name. `qa package` recognizes the container from its bytes, while CLI `import` uses the filename extension. For example, copy a PDF named `edition.data` to `edition.pdf` before importing it. Library callers can select `InputSpec::Pdf` or `InputSpec::Cbz` directly.

### Check space and review an unfinished chapter

```sh
numera-comic-colorizer storage-report --project Book
numera-comic-colorizer estimate --project Book --budget-mib 512 --mode region-flat
numera-comic-colorizer private-proof --project Book --out chapter.proof.pdf
```

`storage-report` counts file lengths under `work/`. Shared files count once in the unique total. If a file cannot be inspected or the identity check reaches its limit, the unique total is unknown. The report excludes deliveries stored elsewhere and never deletes data. `estimate` checks managed buffers without decoding full pages, starting the GPU or spending an image attempt. The estimate includes committed palette dependencies. New dependencies, device availability and actual process memory can change the result.

If an import or another writer holds the chapter lock, wait for it to finish before repeating `storage-report` or `estimate`. Both commands leave the chapter unchanged. Keep lock files in place.

For `private-proof`, approve the current cast packet first. Choose a new path outside `work/` ending in `.proof.pdf`. Every page carries an unfinished label. Unrendered pages use the source. Keep the proof private. Renaming it cannot make it pass `qa package`. Use `export` for the reviewed delivery.

## Architecture

The host and local renderer exchange files. The CLI checks the canonical source before recording a submission intent or accepting a host result. Host ingestion verification checks the successful attempt's saved capability snapshot in `jobs/<job_id>.attempts.json`, regardless of later changes to `work/host-capabilities.json`. Both spatial and palette-only requests carry the reviewed RGB for each resolved region. Only spatial requests include pixel targets. `compose-v2` applies approved colors in linear-light sRGB, retains local source shading, and restores protected pixels after color processing. For resampled screentones, `compose --mode smooth-field --chroma-only` keeps the approved material’s brightness while taking small color variations from the verified proposal. See [architecture](docs/architecture.md) for the data flow and [performance](docs/performance.md) for buffer sizes.

## Workspace layout

| Path | Contents |
| --- | --- |
| `rust/` | Rust crates for project state, I/O, masks, local host exchange, composition, QA, installation, and the CLI. |
| `xtask/` | Project checks, evaluation, and release packaging. |
| [`skills/numera-comic-colorizer/`](skills/numera-comic-colorizer/) | Canonical skill and workflow references. |
| [`skills/numera-comic-colorizer-character-sheets/`](skills/numera-comic-colorizer-character-sheets/) | Six-view references and human cast approval. |
| [`commands/`](commands/) | Host command entry points. |
| [`install/skill-files.txt`](install/skill-files.txt) | Installer asset inventory. |
| [`docs/`](docs/) | Specification, architecture, provenance, and signing metadata. |

## Logging

The CLI timestamps console diagnostics and project logs in UTC. In `work/logs/`, read `run.log` directly or use `run.jsonl` with other tools. Each record includes a `YYYY-MM-DD HH:mm:ss UTC` timestamp and a level (`DEBUG`, `INFO`, `WARNING` or `ERROR`). When a log reaches 1 MiB, the logger rotates it and keeps up to three numbered backups.

If the log is busy or unavailable, the CLI warns on standard error and returns the command's actual result. A log warning alone is no reason to submit a second request. If you lost the response, run `resume --project <book>` and reconcile any pending attempt. A busy `project.lock` still blocks a competing reservation.

The logger redacts credentials, authorization headers, credentialed URLs, and raw image payloads. Check the log before sharing it. For support, attach the relevant log or excerpt and include the command, exit status, and time of the failure. Leave out source art and private data.

## Testing and verification

Use the toolchain pinned in [`rust-toolchain.toml`](rust-toolchain.toml). Every push runs CI, Gitleaks and a separate workspace line coverage check. Coverage must exceed 85%. The coverage workflow publishes the measured percentage for `main` as a single SVG on GitHub Pages. The commit status and badge use the same line counts. Each native job sets `MATRIX_TARGET` to its Rust target triple. A separate job runs the offline evaluator from a staged executable. [CI workflow](https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill/actions/workflows/ci.yml)

The PowerShell examples below use the CI target when set. In a fresh shell they use the pinned compiler's host target.

```powershell
$target = if ($env:MATRIX_TARGET) { $env:MATRIX_TARGET } else { rustc --print host-tuple }
if (-not $target) { throw 'Could not determine the Rust target.' }
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --all-targets --all-features --locked --target "$target" --no-fail-fast
cargo test --workspace --doc --all-features --locked --target "$target" --no-fail-fast
cargo run --locked -p xtask -- verify
cargo run --locked -p xtask -- dependency-report
cargo run --locked -p xtask -- evaluate --offline
```

Offline evaluation uses local fixtures. It does not test a live host route or prove hardware GPU execution. `xtask evaluate --live-results` reports local export validity separately from source-bound original ingestion. A valid local export with no host jobs leaves `A22` at `pending_live_host`; a host attestation does not authenticate the provider.

## Releases and tags

Before tagging a backend change, run the [GPU workstation check](docs/verification.md#opt-in-gpu-workstation-check) on the proposed commit. Record its full SHA, physical adapter, driver, backend, A27 verdict and measured RGBA8 and RGBA16 differences. If the maintainer explicitly defers this check, keep A27 open and state the missing evidence in the release notes. CPU results cannot establish hardware parity.

For `v1.0.6` and later, dispatch the release workflow from the selected version tag after a successful Gitleaks run on the tag push. The tag must point to a commit on `main`. Release checks the exact main commit for coverage and uses its push CI artifacts, falling back to the tag push for CI. Use `v1.7.0` for this release. Before signing, the resolver checks the eight CI jobs, coverage and Gitleaks for both pushes, plus both Dependency Audit jobs and Semgrep on `main`. Tag binaries are eligible only if no main CI run exists. The tags `1.5` and `v1.5.0` still identify the original 1.5 release. The build and signing jobs verify the embedded PNG and native Windows icons. Release reuses the four CI binaries, Authenticode-signs both Windows binaries in the protected `numera-signing` environment, and publishes provenance attestations for all six ZIPs. The signed `SHA256SUMS` covers the ZIPs and `PROVENANCE.json`. Starting with 1.2.4, a separate read-only job downloads all 24 published assets. It checks sizes, digests and signatures against the tagged publisher key, reads the provenance in every ZIP and verifies each GitHub attestation. It then installs all six bundled skills from the signed portable marketplace in an isolated Claude profile. Replacing assets on an existing release requires `allow_overwrite`. [Version tags](https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill/tags) · [Release workflow](https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill/actions/workflows/release.yml)

Use the trusted source copy of [`docs/signing/publisher.json`](docs/signing/publisher.json) to obtain the public key. Do not trust a replacement key solely because it came with the ZIP. In PowerShell 7, change to the download directory. The following commands require OpenSSL on `PATH` and a trusted source checkout at the example path. Set the platform to match your download. The signed checksum file supplies the archive version. Verify the signatures and checksum before extracting the ZIP.

```powershell
$ColorizerPublisher = Get-Content -Raw -Encoding utf8 'G:\Program Files\Numera Comic Colorizer Skill\docs\signing\publisher.json' | ConvertFrom-Json
Set-Content -Encoding ascii -NoNewline -LiteralPath 'publisher-key.pem' -Value $ColorizerPublisher.public_key_pem
openssl dgst -sha256 -verify publisher-key.pem -signature SHA256SUMS.sig SHA256SUMS
if ($LASTEXITCODE -ne 0) { throw 'Checksum signature verification failed.' }
$ColorizerPlatform = 'windows-x64'
$ColorizerNames = @(Get-Content -Encoding utf8 -LiteralPath 'SHA256SUMS' |
    ForEach-Object { ($_ -split '  ', 2)[1] } |
    Where-Object { $_ -clike "numera-comic-colorizer-*-$ColorizerPlatform.zip" })
if ($ColorizerNames.Count -ne 1) { throw 'Expected one archive for this platform.' }
$ColorizerArchive = $ColorizerNames[0]
openssl dgst -sha256 -verify publisher-key.pem -signature "$ColorizerArchive.sig" $ColorizerArchive
if ($LASTEXITCODE -ne 0) { throw 'Archive signature verification failed.' }
$ColorizerExpected = @(Get-Content -Encoding utf8 -LiteralPath 'SHA256SUMS' | Where-Object { ($_ -split '  ', 2)[1] -ceq $ColorizerArchive })
$ColorizerActual = (Get-FileHash -Algorithm SHA256 -LiteralPath $ColorizerArchive).Hash
if ($ColorizerExpected.Count -ne 1 -or ($ColorizerExpected[0] -split '  ', 2)[0] -ine $ColorizerActual) { throw 'Archive checksum did not match.' }
```

For releases that include `PROVENANCE.json`, compare its SHA-256 hash with its line in the verified `SHA256SUMS` before trusting the recorded tag and source SHA.

## Limitations

PDF export preserves the approved page rasters and physical page size, including per-page `/UserUnit`. It does not retain editable PDF vectors or text. For saved projects with `geometry_version < 3`, PDF export and package verification compare the saved geometry against the retained original. Matching cropped and uncropped pages still work. If an older project omitted the crop or did not scale a nondefault unit, reimport the PDF and redo its masks and review. See [format compatibility](docs/compatibility.md#supported-formats).

Failed mask, palette, composition, review, and repair commands restore their prior accepted state. If a process is interrupted, `resume` restores the pending artifact transaction before loading the project. Use `status` or `resume` to identify missing inputs before starting a job. A page with a current review can still receive a late result. Use `repair reopen` first if you intend to replace that page. A partial host image stays recorded for reconciliation and becomes eligible for composition only after the attempt succeeds. Use `export --format pdf` or `--format cbz` when the destination filename does not identify its format.

There is no GUI, bundled image provider, macOS build, or 32-bit build. Visual review remains required even when machine QA passes.

## Author

Author: Kiaro Sama

GitHub: https://github.com/KiaroSama

## License

Copyright (c) Kiaro Sama. Released under the [GNU General Public License v3.0 or later](LICENSE).

## Donate

| Currency | Network | Address |
| --- | --- | --- |
| Bitcoin (BTC) | Bitcoin | `bc1qmth5m03pu5hujw5xw5jmywam3jj3sqwqupesdt` |
| USDT, BNB, USDC, etc. | BEP20 | `0x0Bd0BA443a8B9cf15922bf7f0Bb0a4b495fD06Ef` |
| USDT, TRX, USDC, etc. | TRC20 | `TWBA3xFTqgZAeAYMxqo85xWnzvty3DcAhw` |
| Ethereum (ETH) | ERC20 | `0x0Bd0BA443a8B9cf15922bf7f0Bb0a4b495fD06Ef` |
| TON | TON | `UQCN8Umo_OfOWqImZetQsrNStPcmLkMAKajFyiCOhso23NDb` |
| Litecoin (LTC) | LTC | `ltc1qntqnnrunadurnw4cshv3qgspywrueyyeyngwuy` |
| Solana (SOL) | Solana | `7B2wkczUjmkDhETwQuknBL8sUsbuV7nErxc317TmQuwR` |
| Polygon (POL) | Polygon | `0x0Bd0BA443a8B9cf15922bf7f0Bb0a4b495fD06Ef` |
