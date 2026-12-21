---
description: Check a colorization project or verify an exported package.
argument-hint: '[project.json path, default work/project.json] [package path]'
---

Read the [canonical skill](../../skills/numera-comic-colorizer/SKILL.md) and [quality review](../../skills/numera-comic-colorizer/references/quality-review.md). Treat `$ARGUMENTS` as paths and use `work/project.json` if no project path is supplied. Run `qa check --fail-on-defects` for the built-in policy or `qa check --policy <policy.json> --fail-on-defects` for the selected custom policy. An explicit check without `--policy` selects the built-in policy. Repeat review after a policy change. Prepare a review pack when needed, inspect the required full rendered pages and crops, and use `qa verify-review` on current evidence. For a supplied package, run `qa package` and report pixel, order, and dimension checks. Do not edit art, masks, or palettes during review.
