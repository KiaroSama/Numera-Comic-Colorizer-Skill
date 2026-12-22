# Recovery and resume

Run `storage-report --project <book>` to inventory file lengths under `work/` without changing the chapter. The unique total excludes duplicate hard links and can be unknown. External deliveries are outside this inventory. Never use a size estimate as permission to discard originals or receipts.

If an import or another writer holds the chapter lock, wait for it to finish before repeating `storage-report` or `estimate`. Both commands leave the chapter unchanged. Keep lock files in place.

Run `estimate --project <book> --mode region-flat --budget-mib 512` for a page-by-page managed buffer estimate. Use `--mode smooth-field` for host proposals. This command spends no attempts. Treat an unknown stage or unverified device as requiring a check before composition.

Run `status --project <path>` and `resume --project <path>` on the existing project. Read the journal and `work/logs/` to locate the last committed step. Preserve original files, accepted pages, and passing receipts whose evidence has not changed. Resume only missing or invalidated work.

An older PDF project needs its retained original to verify page size and cropping. A directory at that path cannot stand in for the file. Restore the exact original from your backup and rerun package verification. If the original is lost or the saved crop differs, reimport the source into a new project and review the affected pages again.

If a reviewed page appears under `unaccepted_pages`, look for its entry in `recovery.blocked_review_reasons`. Restore the matching QA, original files and review ledger. Run `qa verify-review` and check `resume` again. This also records an older approval for an unchanged color page without rendering it. Keep a missing receipt out of the host queue until the reviewer explicitly reopens the page.

`ready_job_ids` contains requests whose stored route and current project inputs allow a new attempt. Read `blocked_job_reasons` for each blocked ID. Re-prepare obsolete requests after updating the palette or host. Use `reconcile_attempts` to look up an existing attempt by its original job and attempt IDs. The CLI checks the supplied host capabilities again before recording a new intent.

For a locked chapter, restore a missing palette, style lock or scene context from the matching project revision. On a masked page, both spatial and palette-only requests need the current mask manifest, rasters, `masks/<page>.regions.json` and `regions/<page>.json`. The label counts and bounds must match the rasters. Check `resume` after restoring these files. A blocked request keeps its attempt budget. Reconcile any existing submission before starting another one.

| State | Action |
| --- | --- |
| Intent persisted, outcome unknown | Look up the same attempt ID and existing external handle if present. Do not automatically send another submission. If the host cannot settle the outcome, report it and seek a deliberate decision within the remaining budget. |
| Submitted or pending | Check the original job with bounded waits. Save confirmed status; do not interpret a status event as an image. |
| Successful artifact not ingested | Retrieve the original bytes from that attempt and ingest its matching result. Do not submit again to retrieve an existing artifact. |
| Failed or cancelled | Record the terminal state. A retry needs a deliberate new attempt and remaining budget; do not recycle the old attempt ID. |
| Partial or quarantined | Keep the evidence outside the accepted composite. Confirm role, digest, dimensions, crop identity, and transform; inspect missing or rejected components. |
| Merge interrupted | Reconcile the project journal and receipts. Reject stale generations, refresh changed inputs, and let only the coordinator commit the merge. |
| Review evidence changed | Rebuild affected reports and packs. Obtain fresh Stage 5a receipts, then run `qa verify-review` before export. |

A reviewed page can still have an outstanding host request when the accepted render came from a different source. Reconcile that submission by its existing IDs, including partial and unknown outcomes. The page keeps its approved render and review while you record the terminal result. After the attempt settles, `resume` omits it. A manual `jobs begin-attempt` also stops on a reviewed page. Run `repair reopen --project <path> --page <id>` only if you intend to replace the reviewed work. The existing attempt budget still applies.

```powershell
$colorizerRoot = 'G:\Program Files\Numera Comic Colorizer Skill'
$colorizerExe = Join-Path $colorizerRoot 'bin\numera-comic-colorizer.exe'
$colorizerProject = 'G:\Comics\Chapter 01 Color\work\project.json'
& $colorizerExe status --project $colorizerProject --json
& $colorizerExe resume --project $colorizerProject --json
```

Check each exit status before proceeding. `jobs begin-attempt` and `jobs ingest` hash the current canonical PNG under the workspace lock. If the PNG is missing, unreadable, or changed, begin-attempt does not spend an attempt and ingest quarantines the result without replacing accepted artifacts. Resolve the source issue before retrying.

Keep `work/references/search-rounds.json` and `work/review/<page>.repair-rounds.json`. Resume does not reset the three-round limits for searches or repairs. If you cannot recover the required state, keep the working artifacts for diagnosis and label any preview unfinished. Keep credentials, private URLs, and raw image bytes out of shared diagnostics.
