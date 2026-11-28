# Source preservation

Keep the original input bytes and canonical decoded rasters immutable. Place all masks, proposals, composites, and exports outside the inputs. Use source pixel coordinates for masks and record any crop transform against the full page.

| Mask | Meaning |
| --- | --- |
| `P` | Protected pixels: ink and black structure, text, sound effects, gutters, preserved screentone detail, and any user-protected region. |
| `E` | Pixels authorized for color. |
| `U` | Pixels whose boundary or classification is unresolved. Treat them as protected until reviewed. |
| `A` | Color alpha coverage. It must be zero in `P`, `U`, and outside `E`. |
| `R` | Stable region IDs that bind the geometry to palette, scene, job, and review evidence. |

Use `masks build`, `masks inspect`, and `masks revise` to inspect overlays against the source at full size and around edges. Keep `P`, `E`, and `U` disjoint. Inspect text and enclosed white areas as well as ink boundaries. A conservative uncertain boundary is preferable to color bleed across a contour. A native host mask supplements local protection; it cannot override it.

Before protection review, use `masks revise` with `allow_false_positive_removal: true` in the override JSON and a nonblank reason in `--reason` or the JSON `reason` field. `auto_p_relpath` records the untouched automatic protection and contributes to `mask_sha256`. Label edits and justified corrections leave the remaining automatic pixels eligible for later correction. Keep existing `r` IDs for unchanged editable pixels and assign IDs to newly editable pixels. Reviewed protection and pixels added by hand cannot be removed this way.

Compose in linear-light sRGB from the source and approved color layer. `compose-v2` checks contrast in overlapping 32-, 64-, and 128-pixel windows to retain source shading without discarding bounded smooth color changes. After all color math, GPU work, filtering, and quantization, restore each canonical pixel where `P[x] || U[x] || !E[x]`. The exact encoded source samples must match the output at those coordinates, including alpha. Mask or transform discrepancies are defects, even when the page looks right zoomed out.

Use machine QA and visual review on the same artifact revision. Compare source and output at native resolution and verify package readback against the approved pages. Do not re-encode the final pages in a lossy format.
