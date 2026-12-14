# Quality review and delivery

Run `qa check --project <path>` and `qa review-pack --project <path>` on the current composite. Review requires `compose-v2`; recompose older layers before collecting fresh receipts. Use the machine report and inspect every full rendered page and required crop. Use contact sheets to locate the work.

## Stage 5a: Inspect and record

Open each full rendered page beside the source. Inspect required crops at native resolution, including mask edges, fine ink, text, screentone texture, and region boundaries. Look for wrong costume or identity, palette or style drift, seams, registration errors, and new color contours. Remain read-only on art, masks, and palettes. Record Pass or Fail for each item using its current evidence. If evidence is missing, leave review unfinished.

Use the exact defect codes from policy and locate each finding by page, region, and crop where applicable:

- Preservation: `PROTECTED_PIXEL_CHANGED`, `SOURCE_MUTATED`, `BUBBLE_MASK_INCOMPLETE`, `TEXT_OR_SFX_TINTED`, `INK_DETAIL_LOST`, `SCREENTONE_CHANGED`, `COLOR_BLEED`.
- Color and registration: `WRONG_CHARACTER_STATE`, `PALETTE_DRIFT`, `STYLE_DRIFT`, `NEW_CHROMA_CONTOUR`, `CROP_ALIGNMENT_FAILED`, `REGION_UNRESOLVED`.
- Evidence: `ARTIFACT_NOT_ORIGINAL`, `STALE_RECEIPT`.

The coordinator records receipts in `work/review/ledger.json`. Each receipt binds run, page, item, stage, artifact revision, reviewer role/mode and worker ID, and the source, mask, region map, context, layer, render, and review pack digests. Unknown or duplicate items, stale digests, and self-approval do not pass. If a revision changes after a review, obtain new receipts for the affected evidence.

## Stage 5b: Recheck repaired items

Use `qa repair --project <path>` or `repair plan --project <path>` for failed items only. The planner matches the saved report to the current render revision even when the new PNG has identical bytes. For stale reports or reports from earlier versions that lack a revision, run `qa check` again with the original `--policy` when applicable.

Planning does not spend a round. After recomposition, the first completed QA recheck through `qa check` or `qa review-pack` records one completed repair for each planned region. Repeating either command on the same revision keeps the count unchanged. Keep `work/review/<page>.repair-rounds.json` to retain the three-round limit per region across resumes. Send the new report and review pack to Stage 5a. Stage 5b cannot approve its own repair. If the budget runs out, report the unresolved defects and stop publication.

## Stage 6: Verify continuity and package

Check adjacent pages, scene transitions, and character state against locked decisions. Run `qa check --fail-on-defects` with the selected `--policy` and `qa verify-review` on the current project. Omitting `--policy` on an explicit check selects the built-in policy. Review packs reuse the last checked policy. If a saved policy is missing or its digest changed, restore it or explicitly run a fresh check with the intended policy. A change to the custom policy invalidates the old review even when the images look identical. Refresh the pack and obtain new receipts before exporting. Publication requires both the built-in checks and any saved custom checks for each page. Use `export`, then `qa package --project <path> --package <path>` to reopen each lossless PNG folder, CBZ, or PDF and check pixels, page order, and dimensions. Never waive a failure. Report what passed, what remains blocked, and where the verified outputs and evidence are stored.
