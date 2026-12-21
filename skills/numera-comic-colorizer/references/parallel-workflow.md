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

For a worker who supplied a render or repair, use a writable proposal role (`stage4_color_application` or `stage5b_defect_repair`) with `canonical_writer` false. After merging, the coordinator can run `compose --project BOOK --adopt handoff.json`. Set `plan_sha256` to the digest of the issued plan bytes and `outputs` to a nonempty array. Each object names `page_id`, `worker_id` and `rendered_sha256` for one accepted PNG. Use the worker's actual output hash. The coordinator reproduces the render locally and checks the bytes before committing the revision. A wrong digest, duplicate page, ineligible role, stale generation or missing merge stops adoption. Only an accepted contributor is excluded from independently reviewing that page along with the coordinator.

By default, each shard is a read-only Stage 5a assignment. You can choose the worker at handoff. To bind the worker or request a different role, pass `--assignments roles.json` with one object per actual shard, in source order. For a one-page book, supply one object even when you requested two shards. Here is a two-shard example.

```json
[
  {"worker_id":"reviewer-a","role":"stage5a_adversarial_reviewer","read_only":true,"canonical_writer":false},
  {"worker_id":"reviewer-b","role":"stage5a_adversarial_reviewer","read_only":true,"canonical_writer":false}
]
```

Only `worker_id` is optional. Receipts must name the actual worker. Only `coordinator` can have a canonical write assignment. A Stage 5a reviewer must always be read-only. The CLI accepts at most two distinct workers in addition to the coordinator. Keep the coordinator's `work/batch-generation.json` with the project and leave it out of worker handoffs.

1. The coordinator runs `batch plan --project <book> [--shards N] [--assignments roles.json]`. Read `work/parallel/plan.json`. Each plan has a fresh `generation`, even if the project revision stays the same. Use `batch status` to resume the existing plan. Older plans without a generation or the current assignment list are readable. Issue a new plan and collect fresh receipts before merging them.
2. Assign the contiguous pages at each zero-based `plan.shards[i].first_page` for its `page_count`, in project order. Give the worker the plan file hash, its generation, and the complete `shard_dependencies[i]` object. The CLI verifies each distinct original and all approved files in `references/bank.json`, including approved sheets the palette does not cite. The digests cover the bank, project, palette, originals, canonical pages and current mask, region, layer and render evidence. For any extra file outside that set, record its SHA-256 at handoff and compare it again before accepting the proposal.
3. Collect proposals in the assignment directories. The coordinator writes `work/parallel/shard-<index>.receipt.json` with `plan_sha256` (SHA-256 of the exact saved bytes) and an `assignment` object. Set `project_id`, `project_revision` (from `revision`), `generation`, `worker_id`, `role`, `canonical_writer`, `read_only`, `nested`, `approves_own_work`, ordered `page_ids`, and `dependencies` (copy the assigned digest object unchanged). A Stage 5a reviewer uses `stage5a_adversarial_reviewer` with only `read_only` set to true.
4. Run `batch merge --project <book>`. Only a complete, current partition can replace `work/parallel/merged.json`. Retrying an identical merge returns the same result. Changing a worker after acceptance requires a new plan. A failed merge leaves the last success in place. Check its generation before consuming it. If input bytes changed, resolve the change and issue a new plan. Never relabel an old result with a new generation.
