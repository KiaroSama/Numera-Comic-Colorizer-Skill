use crate::{Result, read_json};
use clap::Parser;
use colorizer_ir::{
    AssignmentReceipt, BatchPlan, ColorizerError, DependencyHashes, Project, SceneContext,
    SceneLightingOverride, Sha256Digest, StageRole,
};
use numera_comic_colorizer_cli::{cli::Cli, run};
use serde::{Deserialize, Serialize};
use std::{ffi::OsStr, fs, io::ErrorKind, path::Path};

#[derive(Deserialize)]
struct Plan {
    project_id: String,
    revision: u64,
    generation: u64,
    plan: BatchPlan,
    shard_dependencies: [DependencyHashes; 2],
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
struct Receipt {
    plan_sha256: Sha256Digest,
    assignment: AssignmentReceipt,
}

struct Round {
    receipts: [Receipt; 2],
    scene: Sha256Digest,
}

fn command<const N: usize>(book: &Path, args: [&str; N]) -> Result<Cli> {
    let argv = ["numera-comic-colorizer", "--json"]
        .map(OsStr::new)
        .into_iter()
        .chain(args.map(OsStr::new))
        .chain([OsStr::new("--project"), book.as_os_str()]);
    Ok(Cli::try_parse_from(argv)?)
}

fn issue(book: &Path, project: &Project) -> Result<Round> {
    let result = run(command(book, ["batch", "plan", "--shards", "2"])?)?;
    let bytes = fs::read(book.join("work/parallel/plan.json"))?;
    let saved: serde_json::Value = serde_json::from_slice(&bytes)?;
    if result != saved || run(command(book, ["batch", "status"])?)? != saved {
        return Err("batch status or plan output differs from the saved plan".into());
    }
    let plan: Plan = serde_json::from_value(saved)?;
    if plan.project_id != project.project_id
        || plan.revision != project.revision
        || plan.generation == 0
        || !plan
            .plan
            .shards
            .iter()
            .map(|s| (s.index, s.first_page, s.page_count))
            .eq([(0, 0, 2), (1, 2, 1)])
    {
        return Err("batch plan lost the current project or ordered three-page partition".into());
    }
    let digest = Sha256Digest::from_bytes(&bytes);
    let receipts = std::array::from_fn(|i| {
        let pages = if i == 0 {
            &project.pages[..2]
        } else {
            &project.pages[2..]
        };
        Receipt {
            plan_sha256: digest.clone(),
            assignment: AssignmentReceipt {
                project_id: project.project_id.clone(),
                project_revision: project.revision,
                worker_id: "reader".into(),
                generation: plan.generation,
                role: StageRole::Stage5aAdversarialReviewer,
                canonical_writer: false,
                read_only: true,
                nested: false,
                approves_own_work: false,
                page_ids: pages.iter().map(|page| page.page_id.clone()).collect(),
                dependencies: plan.shard_dependencies[i].clone(),
            },
        }
    });
    Ok(Round {
        receipts,
        scene: Sha256Digest::from_file(book.join("work/scene-context.json"))?,
    })
}

fn attempt(
    book: &Path,
    current: &Round,
    scenario: &str,
    expected_counts: (usize, usize),
) -> Result<String> {
    let dir = book.join("work/parallel");
    let merged = dir.join("merged.json");
    let scene_changed =
        Sha256Digest::from_file(book.join("work/scene-context.json"))? != current.scene;
    let mut received = 0;
    let mut rejected = 0;
    for (index, expected) in current.receipts.iter().enumerate() {
        let file = dir.join(format!("shard-{index}.receipt.json"));
        if file.try_exists()? {
            let receipt: Receipt = read_json(&file)?;
            let pages = receipt.assignment.page_ids.len();
            received += pages;
            if scene_changed || receipt != *expected {
                rejected += pages;
            }
        }
    }
    if (received, rejected) != expected_counts {
        return Err(format!(
            "{scenario} fixture received {received} pages and rejected {rejected}"
        )
        .into());
    }
    let cli = command(book, ["batch", "merge"])?;
    if expected_counts == (3, 0) {
        let result = run(cli)?;
        let rows = current.receipts.each_ref().map(|r| &r.assignment);
        if result != serde_json::to_value(rows)?
            || result != read_json::<serde_json::Value>(&merged)?
        {
            return Err(format!("{scenario} published the wrong assignments or page order").into());
        }
        let promoted = fs::read(&merged)?;
        if run(command(book, ["batch", "merge"])?)? != result || fs::read(&merged)? != promoted {
            return Err("retry changed an already published merge".into());
        }
    } else {
        let before = fs::read(&merged)?;
        match run(cli) {
            Err(ColorizerError::Io(e)) if received < 3 && e.kind() == ErrorKind::NotFound => {}
            Err(ColorizerError::MissingArtifact(_)) if received < 3 => {}
            Err(ColorizerError::DigestMismatch(_)) if scene_changed => {}
            Err(
                ColorizerError::Validation(_)
                | ColorizerError::StaleRevision { .. }
                | ColorizerError::Conflict(_),
            ) => {}
            Err(error) => return Err(error.into()),
            Ok(_) => return Err(format!("batch merge accepted {scenario}").into()),
        }
        if fs::read(&merged)? != before {
            return Err(format!("{scenario} changed the previous successful merge").into());
        }
    }
    Ok(format!("{scenario} {received}/{rejected}"))
}

pub(super) fn exercise() -> Result<String> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    let input = root.join("pages");
    let book = root.join("book");
    fs::create_dir(&input)?;
    for index in 1u8..=3 {
        image::GrayImage::from_fn(32, 24, |_, y| {
            image::Luma([if y == 0 { 0 } else { 230 - index }])
        })
        .save(input.join(format!("{index}.png")))?;
    }
    run(Cli::try_parse_from([
        OsStr::new("numera-comic-colorizer"),
        OsStr::new("import"),
        input.as_os_str(),
        OsStr::new("--out"),
        book.as_os_str(),
    ])?)?;
    for args in [
        ["masks", "build"],
        ["palette", "propose"],
        ["palette", "lock"],
    ] {
        run(command(&book, args)?)?;
    }
    let work = book.join("work");
    let original = fs::read(work.join("project.json"))?;
    let project: Project = serde_json::from_slice(&original)?;
    if !project
        .pages
        .iter()
        .map(|p| p.page_id.as_str())
        .eq(["p00001", "p00002", "p00003"])
    {
        return Err("the three-page batch fixture imported out of order".into());
    }
    let submit = |receipt: &Receipt, index: usize| -> Result<()> {
        let file = work.join(format!("parallel/shard-{index}.receipt.json"));
        fs::write(file, serde_json::to_vec(receipt)?)?;
        Ok(())
    };
    let first = issue(&book, &project)?;
    submit(&first.receipts[0], 0)?;
    submit(&first.receipts[1], 1)?;
    let mut evidence = vec![attempt(&book, &first, "initial", (3, 0))?];
    let second = issue(&book, &project)?;
    if second.receipts[0].assignment.generation <= first.receipts[0].assignment.generation {
        return Err("replanning without a project change did not advance generation".into());
    }
    evidence.push(attempt(&book, &second, "stale", (3, 3))?);
    submit(&second.receipts[0], 0)?;
    evidence.push(attempt(&book, &second, "mixed generations", (3, 1))?);
    fs::remove_file(work.join("parallel/shard-1.receipt.json"))?;
    evidence.push(attempt(&book, &second, "incomplete", (2, 0))?);
    let mut late: Receipt = read_json(&work.join("parallel/shard-0.receipt.json"))?;
    late.assignment.generation = first.receipts[0].assignment.generation;
    submit(&late, 0)?;
    submit(&second.receipts[1], 1)?;
    evidence.push(attempt(&book, &second, "wrong generation only", (3, 2))?);
    submit(&second.receipts[0], 0)?;

    let path = work.join("scene-context.json");
    let previous = fs::read(&path)?;
    let mut scene: SceneContext = serde_json::from_slice(&previous)?;
    scene.overrides.push(SceneLightingOverride {
        scene_id: "night".into(),
        page_ids: project.pages.iter().map(|p| p.page_id.clone()).collect(),
        temperature_bias: -0.5,
        saturation_multiplier: 0.7,
        tint_srgb: None,
    });
    fs::write(&path, serde_json::to_vec(&scene)?)?;
    evidence.push(attempt(&book, &second, "changed scene", (3, 3))?);
    fs::write(path, previous)?;
    evidence.push(attempt(&book, &second, "restored", (3, 0))?);
    if fs::read(work.join("project.json"))? != original {
        return Err("batch processing changed the saved chapter".into());
    }
    temp.close()?;
    Ok(format!(
        "Two generations, 3 expected pages. Received/rejected pages by input set ({}). Every refused merge preserved the last success.",
        evidence.join(", ")
    ))
}
