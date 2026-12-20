---
description: Plan and recheck a bounded repair for failed colorization items.
argument-hint: '[path to project.json, default work/project.json]'
---

Read the [canonical skill](../../skills/numera-comic-colorizer/SKILL.md) and [quality review](../../skills/numera-comic-colorizer/references/quality-review.md). Use `$ARGUMENTS` as the project path, or use `work/project.json` when omitted. Run `repair plan` against the current QA and review evidence. Repair only failed items and necessary dependencies. Stay within three rounds per region. Recompose the affected work, rebuild its review pack, and hand it back to Stage 5a. Do not approve your own repair or export failing output.
