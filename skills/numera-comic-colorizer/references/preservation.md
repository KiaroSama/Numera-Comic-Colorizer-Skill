# Source preservation

Keep the original input bytes and canonical decoded rasters immutable. Each colorized page must keep the exact source pixel dimensions (`width x height`), with no resizing, cropping, or aspect-ratio distortion. Apply color only; leave line art, textures, screentones, hatching, and object shapes untouched. Never redraw or restyle the source.

Store masks, proposals, composites, and exports separately from the inputs. Use source pixel coordinates for masks. Record any proposal crop transform against the full page; it does not change the source or the final page bounds.

| Mask | Meaning |
| --- | --- |
| `P` | Protected pixels: ink and black structure, text, sound effects, gutters, preserved screentone detail, and any user-protected region. |
| `E` | Pixels authorized for color. |
| `U` | Pixels whose boundary or classification is unresolved. Treat them as protected until reviewed. |
| `A` | Color alpha coverage. It must be zero in `P`, `U`, and outside `E`. |
| `R` | Stable region IDs that bind the geometry to palette, scene, job, and review evidence. |

Keep the source alpha channel unchanged across the entire render. The coverage mask controls how much color to apply. Where coverage is zero, retain every original channel, even inside an editable region. Inspect the failing crop in the review pack before repairing the mask or recomposing.

Use `masks build` for initial masks and `masks inspect` to check overlays against the source at full size. `masks build` refuses to overwrite confirmed or manually added protection, even after a semantic-only edit. Use `masks revise` to change an existing protected mask. Keep `P`, `E`, and `U` disjoint. Check text, enclosed white areas, and ink boundaries. A native host mask cannot override local protection.

Use `masks refine` to split editable flats at narrow openings. Import source-bound external text, balloon or segmentation proposals with `masks import-detections`; every newly covered sample enters U pending review. `masks hints` emits one interior point for each resolved region bound to an approved locked swatch.

Pass `--override <file>` to `masks revise` with the page's `width` and `height` and a value for each of `p`, `e`, `u`, and `a`. Use either an inline array or its `_png` path for each plane. For example:

```json
{
  "width": 1536,
  "height": 1024,
  "p_png": "planes/protection.png",
  "e_png": "planes/editable.png",
  "u_png": "planes/uncertain.png",
  "a_png": "planes/coverage.png",
  "r_png": "planes/regions.png"
}
```

Relative paths resolve from the override JSON. Use regular, non-symlink 8-bit grayscale PNGs at the exact page dimensions. If existing labels still fit the edit, omit `r` and `r_png` to keep them for pixels that remain editable. To supply new labels, use `r_png` for IDs up to 255 or inline `r` for larger IDs. PNG paths keep pixel arrays out of the 16 MiB JSON manifest.

Before protection review, use `masks revise` with `allow_false_positive_removal: true` in the override JSON and a nonblank reason in `--reason` or the JSON `reason` field. `auto_p_relpath` records the untouched automatic protection and contributes to `mask_sha256`. Label edits and justified corrections leave the remaining automatic pixels eligible for later correction. Keep existing `r` IDs for unchanged editable pixels and assign IDs to newly editable pixels. Reviewed protection and pixels added by hand cannot be removed this way.

Compose in linear-light sRGB from the source and approved color layer. `compose-v2` checks contrast in overlapping 32-, 64-, and 128-pixel windows to retain source shading without discarding bounded smooth color changes. After all color math, GPU work, filtering, and quantization, restore each canonical pixel where `P[x] || U[x] || !E[x]`. The exact encoded source samples must match the output at those coordinates, including alpha. Mask or transform discrepancies are defects, even when the page looks right zoomed out.

Machine correspondence QA checks the direction of adjacent tonal edges as well as their absolute contrast and energy. A proposal or render cannot swap light and dark samples across a meaningful edge when the approved palette and coverage baseline retains its source direction. Use machine QA and visual review on the same artifact revision. Compare source and output at native resolution and verify package readback against the approved pages. Keep the approved working pages lossless. Use JPEG only for delivery when requested.

For projects saved with `geometry_version < 3`, PDF export and package verification compare the saved media box, rotation, and crop to the retained original. If the project omitted the source `/CropBox` or did not scale a nondefault `/UserUnit`, reimport the PDF and redo the masks and review. The old masks and review hashes use the earlier geometry.
