---
description: Reconcile an interrupted colorization and continue only unfinished work.
argument-hint: '[path to project.json, default work/project.json]'
---

Read the [canonical skill](../../skills/numera-comic-colorizer/SKILL.md) and [recovery guide](../../skills/numera-comic-colorizer/references/recovery.md). Use `$ARGUMENTS` as the project path, or use `work/project.json` when omitted. Run `status` and `resume` before scheduling work. Reconcile existing attempt IDs and handles without duplicating submissions. Preserve accepted pages and still-current receipts; report unresolved outcomes before proposing a retry.
