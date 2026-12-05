# Color policy

Use a versioned `ColorBible` to record base swatches by character, state, and material, such as `hair.base`. Keep a new outfit, disguise, or transformation distinct when the source shows a different state. Link swatches to evidence and mark them approved, provisional, or conflicted. Do not silently replace a user-locked color.

Put page or scene lighting in `SceneContext`. A warm lamp or cool night can shift the rendering without changing the underlying identity swatch. Recheck adjacent panels when light, costume, or time changes so neither a real change nor a continuity error is flattened by a global palette.

Calibrate the `StyleLock` against representative pages before processing the book. Keep the source's ink, luminance hierarchy, screentones, shading, texture, and highlight placement. Treat saturation, temperature, and backgrounds as deliberate choices. Do not add contour lines, lighting effects, or detail that was absent in the source.

Use `region_flat` by default. Use `smooth_field` when a registered proposal supports a smooth, single-tone color field without adding contours or swallowing texture. A palette-only result supplies swatches; the local compositor derives the color from those swatches and the source.

Use `palette propose` and `palette lock` before application. Use `palette revise` for a reviewed change or `recolor --project <path> --character <id> --state <id> --palette <rev>` to apply a stored next revision that changes one appearance. The archive in `work/references/palette-<rev>.json` must carry the requested revision, its matching content digest and approved evidence for that character, state and material. A region anchor may use independent evidence if its approval and any appearance restrictions also match. Inspect what the revision invalidates and regenerate only dependent layers and review items. A new color revision does not authorize unrelated page changes.

Locking, revising or restoring an archived palette verifies the actual files referenced by approved swatches and anchors. If a file is missing or its bytes changed, restore the approved copy or submit the replacement for review before trying again. A refusal preserves the current palette and project.
