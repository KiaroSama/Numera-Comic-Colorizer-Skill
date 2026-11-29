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

Use `masks build` for initial masks and `masks inspect` to check overlays against the source at full size. `masks build` refuses to overwrite confirmed or manually added protection, even after a semantic-only edit. Use `masks revise` to change an existing protected mask. Keep `P`, `E`, and `U` disjoint. Check text, enclosed white areas, and ink boundaries. A native host mask cannot override local protection.

Before protection review, use `masks revise` with `allow_false_positive_removal: true` in the override JSON and a nonblank reason in `--reason` or the JSON `reason` field. `auto_p_relpath` records the untouched automatic protection and contributes to `mask_sha256`. Label edits and justified corrections leave the remaining automatic pixels eligible for later correction. Keep existing `r` IDs for unchanged editable pixels and assign IDs to newly editable pixels. Reviewed protection and pixels added by hand cannot be removed this way.

Compose in linear-light sRGB from the source and approved color layer. `compose-v2` checks contrast in overlapping 32-, 64-, and 128-pixel windows to retain source shading without discarding bounded smooth color changes. After all color math, GPU work, filtering, and quantization, restore each canonical pixel where `P[x] || U[x] || !E[x]`. The exact encoded source samples must match the output at those coordinates, including alpha. Mask or transform discrepancies are defects, even when the page looks right zoomed out.

Use machine QA and visual review on the same artifact revision. Compare source and output at native resolution and verify package readback against the approved pages. Keep the approved working pages lossless. Use JPEG only for delivery when requested.

For projects saved with `geometry_version < 3`, PDF export and package verification compare the saved media box, rotation, and crop to the retained original. If the project omitted the source `/CropBox` or did not scale a nondefault `/UserUnit`, reimport the PDF and redo the masks and review. The old masks and review hashes use the earlier geometry.
