use crate::{Result, eval_cases::check, read_json};
use clap::Parser;
use colorizer_ir::*;
use colorizer_review::{RegionEvidence, ReviewPack, ReviewPass, review_entry};
use numera_comic_colorizer_cli::{cli::Cli, run};
use serde_json::{Value, json};
use std::{fs, path::Path};

fn command(args: &[&str]) -> Result<Value> {
    Ok(run(Cli::try_parse_from(
        ["numera", "--json"].into_iter().chain(args.iter().copied()),
    )?)?)
}

fn write(path: &Path, value: &impl serde::Serialize) -> Result<()> {
    fs::write(path, serde_json::to_vec(value)?)?;
    Ok(())
}

pub(super) fn exercise() -> Result<String> {
    let tmp = tempfile::tempdir()?;
    let input = tmp.path().join("input");
    let directory = tmp.path().join("project");
    fs::create_dir(&input)?;
    for i in 1..=2 {
        image::RgbImage::from_fn(32, 24, |_, y| image::Rgb([if y == 0 { 0 } else { 240 }; 3]))
            .save(input.join(format!("page-{i}.png")))?;
    }
    image::RgbImage::from_pixel(32, 24, image::Rgb([226, 51, 115]))
        .save(input.join("page-3.png"))?;
    let project_arg = directory.to_str().ok_or("invalid fixture path")?;
    command(&[
        "import",
        input.to_str().ok_or("invalid input path")?,
        "--out",
        project_arg,
    ])?;
    let root = WorkRoot::open(&directory)?;
    command(&["references", "discover", "--project", project_arg])?;
    let bank: ReferenceBankFile = read_json(&root.path().join("references/bank.json"))?;
    let reference = bank.records.first().ok_or("missing colored reference")?;
    let rgb = [252, 255, 255];
    let linear = rgb.map(colorcore_rs::srgb_u8_to_linear);
    let characters: Vec<_> = (1..=2)
        .map(|i| {
            json!({
                "character_id": format!("character-{i}"), "state_id": "default",
                "swatches": {"cloth.base": {"key": "cloth.base", "srgb": rgb,
                    "linear_rgb": linear, "oklab": colorcore_rs::linear_srgb_to_oklab(linear),
                    "evidence_ids": [&reference.ref_id], "version": 1, "status": "approved"}}
            })
        })
        .collect();
    let proposal = tmp.path().join("proposal.json");
    write(
        &proposal,
        &json!({"schema_version":1,"revision":0,"locked":false,
        "characters":characters,"content_sha256":Sha256Digest::from_bytes(b"fixture")}),
    )?;
    command(&[
        "palette",
        "propose",
        "--project",
        project_arg,
        "--file",
        proposal.to_str().ok_or("invalid proposal path")?,
    ])?;
    command(&["palette", "lock", "--project", project_arg])?;
    let project = load_project(&root)?;
    let bind_masks = |id: &str, character: usize, rgb: [u8; 3]| -> Result<()> {
        let inspected = command(&["masks", "inspect", "--project", project_arg, "--page", id])?;
        let masks: MaskSet = serde_json::from_value(inspected[0]["masks"].clone())?;
        let mut regions: RegionEvidence = serde_json::from_value(inspected[0]["regions"].clone())?;
        check(
            !regions.regions.is_empty(),
            "appearance fixture has an editable region",
        )?;
        for region in &mut regions.regions {
            region.resolved = true;
            region.character_id = Some(format!("character-{character}"));
            region.state_id = Some("default".into());
            region.swatch_key = Some("cloth.base".into());
            region.srgb = Some(rgb);
        }
        let plane = |path| -> Result<Vec<u8>> {
            Ok(image::open(root.resolve(path)?)?.to_luma8().into_raw())
        };
        let override_path = tmp.path().join("override.json");
        write(
            &override_path,
            &json!({"width":masks.width,"height":masks.height,
            "p":plane(&masks.p_relpath)?,"e":plane(&masks.e_relpath)?,
            "u":plane(&masks.u_relpath)?,"a":plane(&masks.a_relpath)?,"regions":regions.regions}),
        )?;
        command(&[
            "masks",
            "revise",
            "--project",
            project_arg,
            "--page",
            id,
            "--override",
            override_path.to_str().ok_or("invalid mask override path")?,
        ])?;
        Ok(())
    };
    for (i, page) in project.pages[..2].iter().enumerate() {
        let id = page.page_id.as_str();
        command(&["masks", "build", "--project", project_arg, "--page", id])?;
        bind_masks(id, i + 1, rgb)?;
    }
    let staging = tmp.path().join("exchange");
    colorizer_host::generate_exchange_examples(&staging)?;
    let caps: HostCapabilities = read_json(&staging.join("work/host-capabilities.json"))?;
    let plan = || -> Result<Vec<RenderJobRequest>> {
        Ok(colorizer_host::jobs::prepare_workspace_jobs(
            &root,
            &caps,
            ColorMode::SmoothField,
            None,
        )?)
    };
    let before = plan()?;
    check(
        before.len() == 2
            && before
                .iter()
                .all(|job| job.page_id != project.pages[2].page_id)
            && plan()? == before,
        "only editable pages receive stable jobs during replay",
    )?;
    command(&[
        "compose",
        "--project",
        project_arg,
        "--device",
        "cpu",
        "--mode",
        "region-flat",
    ])?;
    let checked = command(&["qa", "check", "--project", project_arg])?;
    check(
        checked
            .as_array()
            .is_some_and(|rows| rows.iter().all(|r| r["passed"] == true)),
        "all synthetic pages passed QA",
    )?;
    let packs: Vec<ReviewPack> =
        serde_json::from_value(command(&["qa", "review-pack", "--project", project_arg])?)?;
    let project = load_project(&root)?;
    let mut entries = Vec::new();
    for pack in &packs {
        for item in &pack.items {
            entries.push(review_entry(
                &project,
                &root,
                &pack.page_id,
                &ReviewPass {
                    run_id: "palette-fixture",
                    item_id: &item.item_id,
                    mode: ReviewMode::SequentialRolePass,
                    worker_id: None,
                },
            )?);
        }
    }
    let ledger = tmp.path().join("ledger.json");
    write(
        &ledger,
        &ReviewLedger {
            schema_version: 1,
            run_id: "palette-fixture".into(),
            entries,
        },
    )?;
    command(&[
        "qa",
        "verify-review",
        "--project",
        project_arg,
        "--ledger",
        ledger.to_str().ok_or("invalid ledger path")?,
    ])?;
    check(
        plan()?.is_empty(),
        "reviewed pages do not produce another job",
    )?;
    let unaffected = project.pages[1].page_id.clone();
    let file = root.path().join(format!("rendered/{unaffected}.png"));
    let unchanged = Sha256Digest::from_file(&file)?;
    command(&[
        "palette",
        "revise",
        "--project",
        project_arg,
        "--character",
        "character-1",
        "--state",
        "default",
        "--swatch",
        "cloth.base=FCFEFD",
    ])?;
    check(
        Sha256Digest::from_file(&file)? == unchanged,
        "unrelated approved render changed after palette revision",
    )?;
    bind_masks(project.pages[0].page_id.as_str(), 1, [252, 254, 253])?;
    let after = plan()?;
    check(
        after.len() == 1
            && after[0].page_id == project.pages[0].page_id
            && before
                .iter()
                .all(|job| job.render_job_id != after[0].render_job_id)
            && plan()? == after
            && Sha256Digest::from_file(&file)? == unchanged,
        "Scoped palette change replans the affected appearance only; reviewed unaffected render bytes and colored passthrough remain unchanged.",
    )
}

#[cfg(test)]
#[test]
fn reg_accept_palette() {
    exercise().unwrap();
}
