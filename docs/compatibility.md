# Compatibility

## Release targets

The project releases Windows and Linux packages on x64 and arm64 only. There are no macOS or 32-bit packages. The README is English only. See [verification](verification.md) for build and signing results.

| Package | Rust target | Executable |
| --- | --- | --- |
| `windows-x64` | `x86_64-pc-windows-msvc` | `numera-comic-colorizer.exe` |
| `windows-arm64` | `aarch64-pc-windows-msvc` | `numera-comic-colorizer.exe` |
| `linux-x64` | `x86_64-unknown-linux-gnu` | `numera-comic-colorizer` |
| `linux-arm64` | `aarch64-unknown-linux-gnu` | `numera-comic-colorizer` |

The source workspace pins Rust `1.100.1` and uses edition `2024` with Cargo resolver `3`. Rust is a source development requirement; the packaged CLI is a native executable.

## Compute backends

The workspace locks `wgpu` at `31.0.1` and enables DX12 and Vulkan. `--device auto` prefers an available hardware GPU and reports why it falls back to CPU. A software adapter does not count as hardware acceleration. `--device gpu` fails if the program cannot initialize a hardware adapter; `--device cpu` selects the CPU path without probing for a GPU. Since 1.5.1, the 512 MiB default includes page buffers and CPU strips as well as GPU tiles. Large pages that fit the old scratch limit may need a higher `--budget-mib`. See [performance](performance.md) for buffer sizes and [known limitations](known-limitations.md) for untested hardware.

## Supported formats

Import and export support black-and-white and mixed-color manga, manhwa, manhua, and comics in these formats:

| Direction | Formats |
| --- | --- |
| Import | Still PNG, JPEG, WebP, and TIFF images; CBZ and CBR archives; rasterized PDF pages |
| Export (default) | Lossless PNG directory, CBZ, and Flate-compressed raster PDF |
| Export (JPEG) | `.jpg` pages in a directory or CBZ, or `DCTDecode` raster streams in PDF |

Page and character-reference import apply TIFF Orientation before masks, sampling and spread detection. Page imports keep the original TIFF bytes. `references character-import` records the source hash and saves a PNG crop. Keep the original character-reference TIFF separately. To correct an older sideways or mirrored TIFF page, reimport its original into a new workspace and redo masks and review against the upright page.

Password-protected and split RAR `.cbr` archives are unsupported. Deterministic tests cover rejection of encrypted and multi-volume RAR headers without leaving partial project state.

`export --quality` defaults to `lossless`. The pure Rust JPEG encoder uses quality 50 for `very-low`, 68 for `low`, 82 for `medium`, and 92 for `high`. Compression affects delivery files only; `work/originals/` and `work/rendered/` remain untouched. Lossless CBZ can reuse the original PNG, JPEG or WebP for an unchanged color page when its decoded pixels still match the approved canonical PNG. When those pixels differ, the exporter encodes the approved page instead. This keeps an older approval intact even if a decoder update changes how the original looks. A PDF export contains raster pages; it does not recreate the original vector objects or text layer.

For an unchanged colored raster page, PDF export carries a compatible embedded RGB ICC profile from its verified original to the PDF image. This works in the lossless and JPEG presets. Untagged pages, edited pages, and pages imported from PDF use `DeviceRGB`. The lossless preset keeps alpha in a separate grayscale mask. PDF export stops if the unchanged raster's explicit profile is incompatible, and package verification checks the original profile bytes alongside the raster and geometry. The ICC embedding follows the approach used by Numera Comic Builder. [Builder PDF export](https://github.com/KiaroSama/Numera-Comic-Builder/blob/7fd01562e6e60054e4f363cf83277f49b77faf5a/rust/builder-export/src/pdf.rs)

### Still images and chapter metadata

The page reader, character reference reader and host exchange require one still image per file. For an animated PNG, animated WebP or multipage TIFF, choose the intended image and save it separately. Use native grayscale PNG8 for protection, editable, uncertainty and alpha masks. The stored region map needs native grayscale PNG16 so each label keeps its value. Guide artwork, guard and support masks must be single-frame grayscale PNG8 files with only 0 and 255. A visually identical RGB or 1-bit file fails the same checks.

Some [sequential JPEGs store color components in separate scans](https://github.com/etemesi254/zune-image/issues/496). In earlier versions a bright green area could turn dark during import. Numera checks the frame and first scan, then uses [jpeg-decoder 0.3.2](https://docs.rs/jpeg-decoder/0.3.2/jpeg_decoder/struct.Decoder.html) for this layout. It checks the dimensions and pixel budget before decoding. Pages, character references, host originals and delivery checks use the same selection rule. Grayscale, interleaved and progressive JPEGs keep their usual decoder.

The PDF renderer has its own JPEG reader. When it encounters the affected layout in an 8-bit RGB image, Numera decodes the samples in memory and passes lossless data to the renderer. This applies to image objects and inline artwork, including JPEG data split across page streams. Color names follow the page, Form or Type 3 font that uses them. Resource traversal is limited to 1,048,576 steps across page roots, queued values, reference visits and stream uses. If a chapter exceeds the limit, split it into smaller PDFs and retry. An Adobe APP14 transform takes precedence over the PDF transform. Without either, a three-component image uses YCbCr. The original file and its hash stay unchanged. An unsupported color space or a disagreement about dimensions stops import. Export an 8-bit RGB copy from a viewer that shows the expected colors and retry. Keep the original artwork.

If an older import looks wrong, keep the existing workspace and import the original JPEG into a fresh one. Check a known color before approving the replacement. Re-encoding the old canonical page would preserve the wrong color. The change does not apply embedded ICC profiles.

A chapter sidecar can omit the XML declaration. If present, it must begin with `version="1.0"` after `<?xml`, followed by optional `encoding` and then optional `standalone="yes"` or `standalone="no"`. Use UTF-8 with or without a byte order mark. The reader also accepts the UTF8 spelling and US-ASCII for an entirely ASCII file. Empty or XML-whitespace-only sidecars count as absent. Correct an invalid declaration at the source before retrying. Package verification applies the same rules to a delivered CBZ.

CBZ import and package QA reject duplicate member names, including repeated page paths and repeated `ComicInfo.xml` entries. Rebuild the archive with a unique path for every page and at most one chapter sidecar. Retry a rejected import in the same workspace. For a chapter already imported with an older CLI, inspect the original archive's complete entry list, then reimport a corrected copy into a new workspace if a page was omitted. Keep the previous workspace until you have compared page order and reviewed the corrected chapter.

CBZ, CBR, and folder imports read `ComicInfo.xml` when present. The ten fields supported through CBZ export are `Title`, `Series`, `Number`, `Volume`, `Summary`, `Writer`, `Penciller`, `Colorist`, `LanguageISO`, and `Manga`. Export regenerates `PageCount` from the delivery and writes `BlackAndWhite=No` when it emits `ComicInfo.xml`. It drops unsupported fields such as `Publisher` and XML comments.

CBZ export checks the escaped, regenerated `ComicInfo.xml` against the 256 KiB limit before encoding pages. If the generated metadata is too large, correct the metadata or choose a page folder or PDF. This refusal leaves the imported source intact.

`<Manga>YesAndRightToLeft</Manga>` sets right-to-left unless you pass `--reading-direction ltr` or `--reading-direction rtl`. Export updates `Manga` to reflect that choice.

`qa package` detects the encoding. All pages must belong to the same export preset family. A byte-identical JPEG kept in a lossless CBZ counts as an original. A new JPEG named `0001.jpg` belongs to a compressed export. Rebuild the entire package if they are mixed. In PDFs the page tree, image streams, soft masks and placement must agree. The page matrix determines the orientation of an embedded JPEG. It requires exact decoded pixels for lossless deliveries (`lossless_verified: true`). For JPEG deliveries it checks page count, natural order, exact dimensions, valid decoding, and bounded RGB fidelity (`lossless_verified: false`). It checks CBZ metadata and verifies that cropped PDF rasters occupy the effective visible page rectangle. `preview` remains a lossless PNG directory with no quality flag.

PDF geometry version `3` records physical PDF points after applying each page's `/UserUnit`; raster dimensions and pixel budgets use the same scale. The unit must be positive and finite. Saved projects with `geometry_version < 3` are checked against the retained original. A missing version counts as `0`. Uncropped and cropped legacy pages, including version-2 pages with the default unit, still work when the saved `/MediaBox`, rotation, and effective `/CropBox` match within 0.001 physical PDF points. Missing source crops, previously unscaled nondefault units, missing or unreadable originals, and mismatched geometry stop export and package verification with reimport guidance. Redo the page masks and review after reimporting.

For large mask revisions, `masks revise --override <file>` accepts `p_png`, `e_png`, `u_png`, `a_png`, and `r_png` paths to page-sized 8-bit grayscale PNGs. Relative paths resolve from the override JSON, and the CLI rejects symlinks. Inline arrays still work for small pages; the JSON limit remains 16 MiB.

## Host packages

| Distribution | Manifest |
| --- | --- |
| Agent plugin | `plugin.json` |
| Claude Code | `.claude-plugin/plugin.json` |
| Codex | `.codex-plugin/plugin.json` |
| Cursor | `.cursor-plugin/plugin.json` |
| Antigravity | `.antigravity-plugin/plugin.json` in the full package, `plugin.json` in the dedicated archive |
| Qwen Code | `qwen-extension.json` |
| Kiro | `plugin.json` and `dev.kiro/INSTRUCTIONS.md` |
| OpenCode | `.opencode/opencode.json` or the optional JavaScript adapters |

The [host guide](plugin-installation.md) covers 22 clients and 18 installer formats for the skill pair. The CLI also supports an explicit skills directory and 15 project destinations. Agent Plugins, Claude Code, Cursor and Muse each have a marketplace index. The two plugin ZIPs contain no executable. Use the corresponding platform ZIP to run the CLI.

The portable installer records only its own assets, refuses unmanaged collisions and leaves other plugins in place. CI checks installation, updates and removal for every layout. The native CLI tests use local files. Marketplace registration, user approvals and host sessions are separate steps.

A host with fixed-size output can use `jobs prepare --target-size <WIDTHxHEIGHT>` or return a verified `UniformScalePad` in `RenderJobResult.declared_transform`. The two scale factors may differ by a ratio of at most `1.01`. Undeclared mismatches and nonuniform distortions beyond that tolerance are quarantined. The final page keeps the exact canonical source dimensions.

## Paths and UTF-8

Quote shell arguments that contain spaces. The CLI accepts paths native to the process running it: drive paths on Windows and POSIX paths on Linux or in WSL. In WSL, use the Linux path visible to the Linux process, such as `/mnt/c/Comics/Chapter 01` for a mounted Windows folder. A remote host or a separate environment must transfer original output files to a local workspace before ingestion; its private paths are not local artifact references.

JSON and text files use UTF-8. Persisted artifact paths are relative to `work/`, use `/` separators, and reject absolute paths, URLs, traversal, and symlink escapes. Unicode names may be used where the underlying filesystem supports them.

PowerShell 7 examples from the project directory, after placing the matching verified executable in `bin/`:

```powershell
$cli = Join-Path $PWD 'bin/numera-comic-colorizer.exe'
& $cli doctor --json
& $cli import 'C:\Comics\Chapter 01.cbz' --out 'C:\Comics\Working Chapter 01' --json
```

In PowerShell 7 on Linux or WSL, use `bin/numera-comic-colorizer` and native POSIX input and output paths.
