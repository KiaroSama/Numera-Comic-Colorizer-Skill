# Reference research

Run `references discover --project <path>` to look for local colored pages and covers and prepare search briefs. The CLI does not search online. Use host search only within the authorized scope and do not upload private source pages or crops to a search tool without permission.

| Priority | Evidence |
| --- | --- |
| 0 | User-locked colors |
| 1 | Local colored pages for the same edition and character state |
| 2 | Official material, including relevant colored covers |
| 3 | Anime reference, labeled as adaptation evidence |
| 4 | Verified web reference |
| 5 | Provisional inference or an artist's proposal |

Compare edition, identity, costume, material, and lighting before sampling color. The priority order only applies to evidence that matches the target. Do not use another costume's color to fill an unknown. Preserve user locks and record disagreements between credible sources rather than averaging them away.

Use at most three search rounds per unresolved character. Start with the series, edition, aliases, and official material; refine with the exact costume or chapter; then try a verified alternate source if needed. Open the actual source page and inspect the image in context. A thumbnail alone does not establish canon. Stop once the question is answered or the cap is reached; leave the color provisional or ask for a user decision when the ambiguity affects application.

Stage approved files locally and ingest the manifest with `references ingest --project <path> --manifest <path>`. Ingest local cover crops and user-locked references without spending a search round. To record a completed external search, pass both `--record-search-round <CHARACTER[:STATE]>` and `--search-round-id <ID>`. Reuse that ID when submitting more evidence from the same search.

Record source type and priority, source page URL, sanitized image URL, retrieval time, attribution, edition, character/state IDs, region or crop, lighting, and status. The CLI computes SHA-256 from local bytes and deduplicates. Keep attribution with the evidence. A source image's availability does not grant permission to redistribute it.
