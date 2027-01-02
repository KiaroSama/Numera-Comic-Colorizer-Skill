---
name: numera-comic-colorizer-character-sheets
description: Use when a comic chapter needs six-view character sheets, colors for a specific era or costume, matching to supplied character images, or human approval of cast references before coloring.
license: GPL-3.0-or-later
metadata:
  version: "1.7.0"
compatibility: Requires the portable numera-comic-colorizer binary on Windows or Linux (x64 or arm64). An artist, supplied artwork, or a host image tool can provide the views.
---

# Character sheets for comic colorization

Prepare one physical color PNG for each appearance in the chapter. Show the complete set of registered sheets to the human and wait for their explicit acceptance before coloring any page.

Use the approved character and state IDs for a named region even when someone entered its color by hand. Check its swatch and RGB against the locked palette. Leave an anonymous direct color unassigned. The host marker `manual-rgb` cannot establish a character, a sheet or a reference crop.

After approval, return the registered sheet IDs and the accepted packet digest to [the chapter skill](../numera-comic-colorizer/SKILL.md). If the host adds a plugin prefix, use its registered name for `numera-comic-colorizer`. Compare `metadata.version` in both loaded `SKILL.md` files with `numera-comic-colorizer --version`. If the host still shows an older copy after an update, start a new session and check again. Hand off the chapter once all three versions match and the approved packet still covers the selected pages.

For any explicitly authorized translation, localization, review report, or user-facing cast notes, load all four native bundled writing skills (`persian`, `persian-writing`, `avoid-ai-writing`, and `ux-writing`) from this repository with zero external dependency. See [editorial handoff](../numera-comic-colorizer/references/editorial-handoff.md).

## Identify the cast and sources

Inspect the selected pages, including flashbacks and any costume, age, injury or disguise changes. Give each character a stable `character_id` and each distinct look a `state_id`. Record which pages use each appearance and what dates the design. Ask the human to resolve materially different plausible looks before preparing the affected sheet.

Start with authorized, era-matched artwork supplied by the user. Check the chapter and volume for labeled artwork, then look for the exact-era design from the publisher or artist. Search under the original name and aliases. Use any official adaptation art only where you can verify the match. Preserve the traits established by same-period monochrome art when color evidence is incomplete. Keep observed details and inferred colors or costume construction in the review notes.

Give `cast scope` a roster with `schema_version: 1` and an `appearances` array of `{character_id, state_id}` entries. Declare named props in `non_cast_props`, using the same entry structure. A `character_id` must not occur in both arrays, even with different states. For a chapter with no visible cast but a named lantern, the roster can be:

```json
{
  "schema_version": 1,
  "appearances": [],
  "non_cast_props": [{"character_id": "lantern", "state_id": "brass"}]
}
```

Use two empty arrays only after confirming the chapter needs no named appearances or props. Every roster still needs a human decision.

## Reuse the angles you have

Use one still image per reference. Supply the original JPEG even if it stores components in separate scans. When a reference comes from a PDF, check a known swatch on the freshly imported page before selecting the crop. If an older import changed a known color, reimport from the original and check its colors, file hash and view rectangles before planning the sheet.

For `cast plan`, write a JSON manifest with `schema_version: 1`, `character_id`, `state_id` and `sources`. For each original source, record `path`, the file's `sha256`, a verifiable `locator` (edition and physical page or original URL), `rights_basis`, `rights` and `views`. Use `user_authorized`, `original_creation`, `licensed` or `public_domain` as the rights basis and record the actual permission or license in `rights`. Each `views` entry has a `view` name and a measured `rect` containing integer pixel `[x, y, width, height]` from the upper left after image orientation. Measure only angles the source actually shows.

| Row | Required views |
| --- | --- |
| Face | `face_front`, `face_three_quarter`, `face_profile` |
| Full body, including feet | `body_front`, `body_side`, `body_back` |

When `cast plan` reports `reuse_complete`, keep a suitable complete PNG as supplied or assemble the six existing views onto a common canvas. When it reports `complete_missing`, request only the listed `missing_views`. Give the artist or host the actual authorized source images in addition to the prompt. Ask for the same age, hair, outfit, proportions and asymmetric details on the correct anatomical side. Use neutral lighting so the sheet can guide page palettes. Keep the original result and the source files with their hashes. Send material externally only with authorization for the actual destination. If an image tool is unavailable, obtain the missing views from the artist or user.

Open the assembled or supplied RGB/RGBA PNG at native size. Verify that every angle is distinct, the measurements match the art, and details such as handedness and costume fastenings agree across views. For `cast register`, write a sheet JSON with `schema_version: 1`, `character_id`, `state_id`, `revision`, `era`, `identity`, `image` (`path` and file `sha256`), the six measured `views`, the original `sources`, and `reconstructed_views` naming every angle you had to create. Use an empty list when all angles were reused. For a genuinely neutral design, record the supporting evidence in `achromatic_reason`. Resolve input paths from the directory of their JSON manifest.

Set `PROJECT` to the imported project's `work/project.json`. Run `cast plan` and `cast register` for each appearance.

```sh
numera-comic-colorizer cast scope --project "$PROJECT" --roster roster.json
numera-comic-colorizer cast plan --project "$PROJECT" --manifest sources.json --json
# Obtain and measure the required views, then register each appearance.
numera-comic-colorizer cast register --project "$PROJECT" --sheet sheet.json
packet=$(numera-comic-colorizer cast approval-packet --project "$PROJECT" --json) || exit 1
printf '%s\n' "$packet" | jq -e 'type == "object" and .schema_version == 1 and (.packet_sha256 | type == "string" and test("^[0-9a-f]{64}$")) and (.project_id | type == "string") and (.appearances | type == "array") and (.sheets | type == "array")' >/dev/null || exit 1
# Publish once. Noclobber also protects an existing packet if another process writes it.
packet_path=cast-review.json
test ! -e "$packet_path" && test ! -L "$packet_path" || exit 1
(set -C; printf '%s\n' "$packet" > "$packet_path") || exit 1
```

## Show the sheets and wait for approval

Open every PNG at `sheets[].sheet.image.path` in the packet, relative to the project's `work/` directory. Show or attach the registered PNGs so the human can inspect each sheet. Include the appearance IDs, source credits, reconstructed angles and unresolved color details. Ask for a decision on the full set identified by `packet_sha256`. Keep page coloring paused while the decision is pending. A summary, agent review, or delivery deadline supplies no human decision.

After the human replies, save a receipt with `schema_version: 1`, that `packet_sha256`, the actual `human_id`, their `decision` (`accept` or `reject`) and `evidence` referencing their reply. Pass it to `cast human-approve --project "$PROJECT" --receipt receipt.json`. Use `cast status --project "$PROJECT" --json` to confirm current acceptance before handing the approved colors to palette planning, page job preparation or composition. For a rejection or changed sheet or roster, issue the current packet and get a new decision before coloring.

Adapted from Kiaro Sama's Numera Comic Builder at commit `e6c9a2353d646b9657d36f1b0e489bc04a74326d` under GPL-3.0-or-later. [Cast sourcing](https://github.com/KiaroSama/Numera-Comic-Builder/blob/e6c9a2353d646b9657d36f1b0e489bc04a74326d/skills/numera-comic-cast/SKILL.md) · [Renditions and approval](https://github.com/KiaroSama/Numera-Comic-Builder/blob/e6c9a2353d646b9657d36f1b0e489bc04a74326d/skills/numera-comic-cast-renditions/SKILL.md)
