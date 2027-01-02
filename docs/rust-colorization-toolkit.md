# Gap-aware flatting, detector proposals and color hints

These commands operate on one page in its canonical pixel coordinate system. Use the page ID from the project and the paths for your installation. In PowerShell 7:

```powershell
$project = 'G:\Program Files\Portable\Scripts\Story'
$page = 'p00001' # First page of a fresh import. On resume, use page_id from work/project.json.
numera-comic-colorizer masks build --project $project --page $page
numera-comic-colorizer masks refine --project $project --page $page --radius 2 --ink-threshold 32
numera-comic-colorizer masks inspect --project $project --page $page
```

## Refine existing flats

`--ink-threshold` is an inclusive threshold on a temporary 8-bit luminance image (default 32). `--radius` is a Manhattan distance in source pixels (1–16, default 2). Inside each existing editable label, four-connected light interiors wider than the contraction become seeds. A multi-source flood grows them across light pixels first, then through residual thin features and ink. Light flecks below the seed size do not generate separate flats. Editable components without any seed still receive a label.

A narrow break in an outline may disappear in the contracted cores, while larger openings can leave distinct objects joined. Fine details connected by a narrow neck may split. Inspect the overlay and region IDs before assigning swatches. The original raster, coverage and class masks stay intact. Labels use the full nonzero `u16` range and reserve zero for the background. More than 65,535 required labels fails the operation.

A changed refinement or detection import writes a new mask revision, clears dependent render and review state, and makes changed regions unresolved. Exactly unchanged region shapes keep their existing evidence. When preparing host jobs, numeric palette anchors must still agree with the resolved character, state, swatch and color on the current page. A geometry change withdraws obsolete mappings and references used exclusively by those mappings. Repeating a transform that makes no changes keeps the current revision.

## Import external proposals

Use a JSON document containing the current page identity, dimensions and digests from `masks inspect`. This PowerShell example assumes the page contains the indicated coordinates:

```powershell
$inspected = numera-comic-colorizer --json masks inspect --project $project --page $page | ConvertFrom-Json
$mask = $inspected[0].masks
$manifest = @{
    schema_version = 1
    page_id = $mask.page_id
    source_sha256 = $mask.source_sha256
    mask_sha256 = $mask.mask_sha256
    width = $mask.width
    height = $mask.height
    detections = @(
        @{ kind = 'bubble'; bounds = @(30, 50, 120, 60) }
        @{ kind = 'text_bubble'; bounds = @(40, 65, 80, 18) }
        @{ kind = 'text_free'; bounds = @(12, 200, 72, 20) }
        @{ kind = 'uncertain_region'; runs = @(@(18, 100, 8), @(19, 101, 7)) }
    )
}
$manifest | ConvertTo-Json -Depth 8 | Set-Content -Encoding utf8 detections.json
numera-comic-colorizer masks import-detections --project $project --page $page --manifest detections.json
```

Boxes are zero-based `[x, y, width, height]` with exclusive right and bottom edges. A segmentation region supplies horizontal runs `[x, y, length]`. Convert provider coordinates into this frame before import. Every covered editable sample moves to U with zero coverage and label. Samples already in P, U or outside E retain their current class. Overlaps are idempotent. The 16 MiB JSON limit and an aggregate rectangle/run area budget of eight page areas bound input work. Stale digests, unknown classes, empty runs and out-of-bounds geometry fail before publishing changes.

Review the proposed uncertainty against the canonical source. Use `masks revise` to resolve it. Rebuilding retains existing U pixels. External boxes alone do not establish confirmed text, character identity or color approval.

## Export approved sparse hints

After locking the palette and resolving region evidence with `character_id`, `state_id`, `swatch_key` and matching `srgb`, export the hints for a consumer that accepts source-space point controls:

```powershell
numera-comic-colorizer --json masks hints --project $project --page $page |
    Set-Content -Encoding utf8 hints.json
```

The manifest contains the page dimensions, source digest, mask and palette revisions and digests. Each hint includes the numeric region ID, zero-based `xy`, approved sRGB, swatch version and character/state keys. By default, the command emits one point per approved region. The point maximizes city-block distance from a different label, noncolorable sample or page exterior. Ties select the first row, then the first column. A boundary pixel has clearance 1. Each point lies in E with positive A, nonzero native source alpha, its own region ID and source luminance above the native compositor’s preserved-ink threshold (0.01 in linear light). Unresolved and unnamed local-RGB regions have no named palette hint. Zero-coverage, entirely transparent and entirely ink-dark regions have no point.

For a consumer that benefits from several hints across a large region, pass `--spacing <PIXELS>`, for example `--spacing 96`. The spacing must be a positive integer in source pixels. The command keeps each region’s default point first, then adds eligible grid points in reading order with clearance of at least two pixels. The grid steps are at least the requested spacing. Each region can emit up to 12 points in total. Small or narrow regions can still return only the default point. A consumer operating at a different resolution must map the hinted coordinates with the same transform as the source image.

Coverage counts include all positive-A pixels with nonzero native source alpha above that ink threshold, the subset belonging to hinted regions, and the remainder. Each region contributes its pixel count once, even when it emits several points. The per-point `active_pixels` field describes the whole region. These counts measure the areas represented by sparse hints. They do not predict output quality. The deterministic image-geometry passes run on CPU. The existing compositor still selects its configured GPU or CPU backend.

### Restore confirmed artwork within uncertain regions

A detector rectangle can cross both lettering and illustrated material. To restore the material, use `masks revise` with the usual destination-page override and an optional `reviewed_uncertainty` object. It identifies the original page and current mask by `source_sha256` and `mask_sha256`. Supply `reviewer`, an inspection `reason`, and four images. Each image entry has a `png` path and the SHA-256 of its encoded bytes in `sha256`.

| Entry | Contents in destination-page coordinates |
| --- | --- |
| `guide` | Registered RGB or RGBA color proposal |
| `illustration` | Confirmed illustrated surfaces traced on this edition |
| `support` | Samples where the registered color guide is reliable |
| `keep` | This edition’s lettering, watermarks and other marks to preserve |

The three masks are binary 8-bit grayscale PNGs. For every sample moving from uncertain to editable, the CLI checks both positive masks, the keep mask, the source ink level and the actual guide color. A stale digest or a single unsupported sample rejects the entire revision. The saved mask metadata records the reviewer, reason, sample count and input digests. Normal mask protections and the separate reason for removing an automatic protection false positive still apply.

## Apply reviewed guide colors

Build or revise the target page's masks, lock its palette, then project a guide onto that edition's canonical page. Review the projected candidate and its support at native resolution. Use the same mask revision for the projection and the color request.

```powershell
numera-comic-colorizer masks guide-colors --project $project --page $page --manifest colors.json
numera-comic-colorizer compose --project $project --mode region-flat
```

The JSON request requires `schema_version` (1), `project_id`, `page_id`, `source_sha256`, `prior_mask_sha256`, `palette_sha256` (the locked palette's `content_sha256`), `guide_request_sha256`, `guide_receipt_sha256`, `reviewer`, `reason` and `samples`. Where cast review is active, include the current `cast_approval_sha256`. Hash the exact projection receipt and request bytes. The command checks those files, both projected PNGs and the current source, mask and palette.

Set each sample's numeric `region_label`, zero-based `xy` and `max_rgb_distance` (0–442). For example, take one sample in the face and another inside the iris when they share a label. A projected guide represents the full-coverage tint of the source. The command recovers its material factor in linear light, clamps it to the compositor's range and encodes it as sRGB. The nearest eligible sample in the original label wins within its stated distance in that material color space. If an editable pixel is equally close to multiple eligible samples, the command rejects the entire revision without changing the mask or palette. Narrow the reviewed distance limits or revise the samples to resolve the ambiguity. Native composition applies coverage from `A` once.

State the locked `character_id`, `state_id` and `swatch_key` inside the sample's `swatch` object for managed-cast colors and when splitting an already bound region. The guide sample decides membership. A locked swatch supplies its exact palette color. With no cast workflow or parent identity, the reviewed guide material can supply the native color.

The command changes region labels and their color evidence. Protection, uncertainty, editable and alpha planes are preserved. Pixels outside guide support, transparent source pixels and retained black ink receive no new color. By default, unmatched pixels retain their prior evidence. Set `leave_unmatched_uncolored` to `true` when you have reviewed the selected region and want its previously unresolved remainder to stay uncolored. Apply guide colors before adding source-scoped palette anchors. The command reports revised regions and a receipt with projected sample colors, material colors, pixel counts and digests.
