mod support;
use serde_json::{Value, json};
use std::{fs, path::Path};
use support::{ok, read, run};

fn stage_three(cwd: &Path) {
    let example =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/character-correspondence");
    let file = |name| example.join(name).to_str().unwrap().to_owned();
    ok(cwd, ["import", &file("page.png"), "--out", "Book"]);
    ok(cwd, ["masks", "build", "--project", "Book"]);
    fs::copy(
        example.join("sheet.png"),
        cwd.join("Book/work/references/sheet.png"),
    )
    .unwrap();
    let original: Value = read(example.join("result.json"));
    for first in [true, false] {
        let size = if first { "1" } else { "256" };
        let packet = ok(
            cwd,
            [
                "references",
                "correspondence-prepare",
                "--project",
                "Book",
                "--sources",
                &file("sources.json"),
                "--page",
                "p00001",
                "--batch-size",
                size,
            ],
        );
        let mut proposal = original.clone();
        proposal["request_sha256"] = packet["request_sha256"].clone();
        proposal["request_id"] = packet["request_id"].clone();
        if first {
            proposal["assignments"].as_array_mut().unwrap().truncate(1);
        }
        proposal["unresolved"] = json!([]);
        fs::write(
            cwd.join("result.json"),
            serde_json::to_vec(&proposal).unwrap(),
        )
        .unwrap();
        ok(
            cwd,
            [
                "references",
                "correspondence-import",
                "--project",
                "Book",
                "--proposal",
                "result.json",
            ],
        );
        if first {
            ok(cwd, ["palette", "lock", "--project", "Book"]);
        }
    }
}

const DRAFT: &str = "references/palette-proposal.json";

fn snapshot(work: &Path) -> Vec<Vec<u8>> {
    [
        "project.json",
        "color-bible.json",
        DRAFT,
        "references/bank.json",
        "references/correspondence-materials.json",
        "masks/p00001.regions.json",
    ]
    .map(|f| fs::read(work.join(f)).unwrap())
    .to_vec()
}

#[test]
fn staged_approval_preserves_the_other_appearance_and_explicit_file_contract() {
    for order in [
        [("ren", "summer"), ("mira", "spring")],
        [("mira", "spring"), ("ren", "summer")],
    ] {
        let (temp, _) = support::chapter().unwrap();
        let cwd = temp.path();
        stage_three(cwd);
        let work = cwd.join("Book/work");
        let draft = work.join(DRAFT);
        let original = fs::read(&draft).unwrap();
        let before = snapshot(&work);
        let [(first, state), (next, remaining)] = order;
        assert!(
            !run(
                cwd,
                [
                    "palette",
                    "revise",
                    "--project",
                    "Book",
                    "--character",
                    first,
                    "--state",
                    state,
                    "--file",
                    draft.to_str().unwrap()
                ]
            )
            .status
            .success()
        );
        assert!(
            !run(
                cwd,
                [
                    "palette",
                    "revise",
                    "--project",
                    "Book",
                    "--character",
                    "unknown",
                    "--state",
                    state
                ]
            )
            .status
            .success()
        );
        assert_eq!(snapshot(&work), before);
        let publish = |character, state| {
            ok(
                cwd,
                [
                    "palette",
                    "revise",
                    "--project",
                    "Book",
                    "--character",
                    character,
                    "--state",
                    state,
                ],
            )
        };
        let revised = publish(first, state);
        assert_eq!(revised["palette"]["revision"], 2);
        assert_eq!(
            revised["palette"]["characters"].as_array().unwrap().len(),
            2
        );
        let approved: Value = read(work.join("references/bank.json"));
        let pending: Value = read(work.join("references/correspondence-materials.json"));
        assert_eq!(approved["records"].as_array().unwrap().len(), 2);
        assert_eq!(pending["records"].as_array().unwrap().len(), 1);
        assert_eq!(pending["records"][0]["state_id"], remaining);
        assert_eq!(pending["records"][0]["status"], "provisional");
        let rebased: Value = read(&draft);
        assert_eq!(rebased["revision"], 2);
        assert_eq!(rebased["locked"], false);
        let unchanged = snapshot(&work);
        assert!(
            !run(
                cwd,
                [
                    "palette",
                    "revise",
                    "--project",
                    "Book",
                    "--character",
                    first,
                    "--state",
                    state
                ]
            )
            .status
            .success()
        );
        assert_eq!(snapshot(&work), unchanged);
        fs::write(&draft, &original).unwrap();
        let stale = snapshot(&work);
        assert!(
            !run(
                cwd,
                [
                    "palette",
                    "revise",
                    "--project",
                    "Book",
                    "--character",
                    next,
                    "--state",
                    remaining
                ]
            )
            .status
            .success()
        );
        assert_eq!(snapshot(&work), stale);
        fs::write(&draft, &unchanged[2]).unwrap();
        let patch = work.join(pending["records"][0]["local_relpath"].as_str().unwrap());
        let good_patch = fs::read(&patch).unwrap();
        fs::write(&patch, b"interrupted copy").unwrap();
        assert!(
            !run(
                cwd,
                [
                    "palette",
                    "revise",
                    "--project",
                    "Book",
                    "--character",
                    next,
                    "--state",
                    remaining
                ]
            )
            .status
            .success()
        );
        assert_eq!(snapshot(&work), unchanged);
        fs::write(&patch, good_patch).unwrap();
        let final_palette = publish(next, remaining);
        assert_eq!(final_palette["palette"]["revision"], 3);
        let pending: Value = read(work.join("references/correspondence-materials.json"));
        assert!(pending["records"].as_array().unwrap().is_empty());
        let hints = ok(
            cwd,
            ["masks", "hints", "--project", "Book", "--page", "p00001"],
        );
        assert_eq!(hints["palette_rev"], 3);
        let colors: Vec<_> = hints["hints"]
            .as_array()
            .unwrap()
            .iter()
            .map(|hint| (&hint["region_id"], &hint["srgb"]))
            .collect();
        assert_eq!(
            serde_json::to_value(colors).unwrap(),
            json!([[1, [160, 55, 50]], [2, [45, 65, 164]], [3, [50, 154, 60]]])
        );
        let stored: colorizer_ir::ColorBible = read(work.join("references/palette-3.json"));
        let reported: colorizer_ir::ColorBible =
            serde_json::from_value(final_palette["palette"].clone()).unwrap();
        assert_eq!(stored, reported);
    }
}
