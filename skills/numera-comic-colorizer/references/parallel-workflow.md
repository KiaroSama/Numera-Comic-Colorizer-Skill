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

## Batch receipts

1. The coordinator runs `batch plan --project <book> [--shards N]`. Read `work/parallel/plan.json`. Each plan has a fresh `generation`, even if the project revision stays the same. Use `batch status` to resume the existing plan. Older plans without a generation are readable. Issue a new plan and collect fresh receipts before merging them.
2. Assign the contiguous pages at each zero-based `plan.shards[i].first_page` for its `page_count`, in project order. Give the worker the plan file hash, its generation, and the complete `shard_dependencies[i]` object. These digests cover shared project and palette context, originals, canonical pages and the current mask, region, layer and render evidence. Check additional task-specific inputs separately.
3. Collect proposals in the assignment directories. The coordinator writes `work/parallel/shard-<index>.receipt.json` with `plan_sha256` (SHA-256 of the exact saved bytes) and an `assignment` object. Set `project_id`, `project_revision` (from `revision`), `generation`, `worker_id`, `role`, `canonical_writer`, `read_only`, `nested`, `approves_own_work`, ordered `page_ids`, and `dependencies` (copy the assigned digest object unchanged). A Stage 5a reviewer uses `stage5a_adversarial_reviewer` with only `read_only` set to true.
4. Run `batch merge --project <book>`. Only a complete, current partition can replace `work/parallel/merged.json`. A failed merge leaves the last success in place. Check its generation before consuming it. If input bytes changed, resolve the change and issue a new plan. Never relabel an old result with a new generation.
