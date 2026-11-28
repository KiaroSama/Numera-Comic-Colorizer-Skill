# Quality review and delivery

Run `qa check --project <path>` and `qa review-pack --project <path>` on the current composite. Use the machine report and actual image comparisons. Zoomed-out contact sheets help locate work; they do not replace inspection of every full rendered page and every required crop.

## Stage 5a: Inspect and record

Open each full rendered page beside the source. Inspect required crops at native resolution, including mask edges, fine ink, text, screentone texture, and region boundaries. Look for wrong costume or identity, palette or style drift, seams, registration errors, and new color contours. Remain read-only on art, masks, and palettes. Record Pass or Fail for each item using its current evidence. If evidence is missing, leave review unfinished.

Use the exact defect codes from policy and locate each finding by page, region, and crop where applicable:

- Preservation: `PROTECTED_PIXEL_CHANGED`, `SOURCE_MUTATED`, `BUBBLE_MASK_INCOMPLETE`, `TEXT_OR_SFX_TINTED`, `INK_DETAIL_LOST`, `SCREENTONE_CHANGED`, `COLOR_BLEED`.
- Color and registration: `WRONG_CHARACTER_STATE`, `PALETTE_DRIFT`, `STYLE_DRIFT`, `NEW_CHROMA_CONTOUR`, `CROP_ALIGNMENT_FAILED`, `REGION_UNRESOLVED`.
- Evidence: `ARTIFACT_NOT_ORIGINAL`, `STALE_RECEIPT`.

The coordinator records receipts in `work/review/ledger.json`. Each receipt binds run, page, item, stage, artifact revision, reviewer role/mode and worker ID, and the source, mask, region map, context, layer, render, and review pack digests. Unknown or duplicate items, stale digests, and self-approval do not pass. If a revision changes after a review, obtain new receipts for the affected evidence.

## Stage 5b: Recheck repaired items

Use `repair plan --project <path>` for failed items only, with at most three rounds per region. Fix the smallest cause and rebuild affected artifacts. Generate a fresh machine report and review pack and send the changed evidence to Stage 5a. Stage 5b cannot approve its own repair. If the budget runs out, report the unresolved defects and stop publication.

## Stage 6: Verify continuity and package

Check adjacent pages, scene transitions, and character state against locked decisions. Run `qa check` and `qa verify-review` on the current project. Do not export if either fails. Use `export`, then `qa package --project <path> --package <path>` to reopen each lossless PNG folder, CBZ, or PDF and check pixels, page order, and dimensions. Never waive a failure. Report what passed, what remains blocked, and where the verified outputs and evidence are stored.
