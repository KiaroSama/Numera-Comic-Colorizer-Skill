# Parallel workflow

Run sequentially by default. Use real host subagents only when the user or session has authorized parallel mode for this workflow. If authorization is missing or the host has no workers, run the roles sequentially. Authorization to use workers does not authorize sending pages to an outside service.

## Limits

| Lane | Default and boundary |
| --- | --- |
| Workflow agents | One coordinator plus an initial cap of two workers. Respect a lower user cap and available host slots. Ask before increasing the agreed cap. Workers cannot spawn nested subagents. |
| CLI batch shards | Two by default. Clamp to one for one-page books and record the diagnostic. Shards are not agents. |
| Independent book planning | `min(available_parallelism, 4, book_count)`. Do not apply this cap to workflow agents or host image tools. |
| Host image tool | One pending submission per coordinator by default. Track outstanding attempts even when workers are idle. |

## Assign and cross-review

The coordinator is the single canonical writer. Workers can read assigned evidence and write proposals only under `work/parallel/<run>/<assignment>/`. The coordinator alone commits edits, review approvals, merged receipts, exports, and shared logs. Workers cannot use CLI writers against the shared project.

Keep dependent pages together or schedule them in source order. Parallelize only assignments with a shared, current context and no unresolved dependencies between them. For each assignment, provide:

- Run and assignment IDs, generation, role, expected page/region IDs, reading order, output directory, and checkpoint.
- Actual source images and needed crops, masks, mappings, reference evidence, locked state and palette/style/scene revisions, and existing draft or rendered evidence when reviewing.
- Snapshot receipt with the supplied artifact and context digests. Name unresolved decisions and state how workers should report conflict, failure, or uncertainty.

Cross-review between workers after their proposals exist. A worker cannot be the only reviewer of its own proposal and cannot approve its own repair. Record the actual worker ID and `review_mode`: `independent_agent` when another real agent performed the review, or `sequential_role_pass` for separate roles in one agent. Never use `independent_agent` for named roles within one agent.

## Reconcile and resume

Validate assignment IDs, generation, expected results, and source/mask/context and artifact digests against the current state. Reject late, duplicate, or stale results. Keep them outside canonical state if they are needed for diagnosis. Integrate accepted results in source order and refresh any downstream assignments whose inputs changed. Record effective mode, worker cap, merges, and unresolved work.

On cancellation, account for the old worker before reassigning its IDs. Resume only unaccepted work with a fresh assignment generation. Finish or cancel all workers before delivery and use the same QA and package checks as sequential mode.
