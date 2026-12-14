use std::{
    fs,
    path::{Path, PathBuf},
};

use colorcore_rs::{linear_srgb_to_oklab, srgb_u8_to_linear};
use colorizer_ir::{
    ColorBible, MaskSet, Project, ReferenceBankFile, ReviewLedger, ReviewMode, Sha256Digest,
    WorkRoot,
};
use colorizer_review::{RegionEvidence, ReviewPack, ReviewPass, review_entry};
use image::{Rgba, RgbaImage};
use serde::Serialize;
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::support::{chapter, ok, read};

pub struct Flow {
    pub temp: TempDir,
    pub work: PathBuf,
}

pub fn write(path: impl AsRef<Path>, data: &impl Serialize) {
    fs::write(path, serde_json::to_vec(data).unwrap()).unwrap();
}

impl Flow {
    pub fn new(mono_pages: usize) -> Self {
        let (temp, input) = chapter().unwrap();
        for i in 0..mono_pages {
            let mut art = RgbaImage::from_pixel(32, 24, Rgba([240, 240, 240, 255]));
            for x in 0..32 {
                art.put_pixel(x, 0, Rgba([0, 0, 0, 255]));
            }
            art.save(input.join(format!("page_{}.png", i + 2))).unwrap();
        }
        RgbaImage::from_pixel(32, 24, Rgba([226, 51, 115, 255]))
            .save(input.join("page_10.png"))
            .unwrap();
        ok(
            temp.path(),
            ["import", input.to_str().unwrap(), "--out", "Story 色"],
        );
        Self {
            work: temp.path().join("Story 色/work"),
            temp,
        }
    }

    pub fn ok<const N: usize>(&self, args: [&str; N]) -> Value {
        ok(self.temp.path(), args)
    }
    pub fn project_arg(&self) -> &str {
        "Story 色"
    }
    pub fn project(&self) -> Project {
        read(self.work.join("project.json"))
    }

    pub fn lock_palette(&self, mono_pages: usize) {
        let result = self.ok(["references", "discover", "--project", self.project_arg()]);
        assert_eq!(result["reference_count"], 1);
        let bank: ReferenceBankFile = read(self.work.join("references/bank.json"));
        let evidence = &bank.records[0];
        assert_eq!(
            evidence.sha256,
            Sha256Digest::from_file(self.work.join(evidence.local_relpath.as_str())).unwrap()
        );
        let characters = (0..mono_pages).map(|i| {
            let rgb = [252,255,255];
            let linear = rgb.map(srgb_u8_to_linear);
            json!({"character_id": format!("character-{}",i+1),"state_id":"default","swatches":{"cloth.base":{
                "key":"cloth.base","srgb":rgb,"linear_rgb":linear,"oklab":linear_srgb_to_oklab(linear),
                "evidence_ids":[&evidence.ref_id],"version":1,"status":"approved"
            }}})
        }).collect::<Vec<_>>();
        write(
            self.temp.path().join("proposal.json"),
            &json!({"schema_version":1,"revision":0,"locked":false,"characters":characters,"content_sha256":Sha256Digest::from_bytes(b"initial proposal")}),
        );
        let proposal = self.ok([
            "palette",
            "propose",
            "--project",
            self.project_arg(),
            "--file",
            "proposal.json",
        ]);
        assert_eq!(proposal["locked"], false);
        assert_eq!(proposal["characters"].as_array().unwrap().len(), mono_pages);
        let locked = self.ok(["palette", "lock", "--project", self.project_arg()]);
        assert_eq!(locked["palette"]["locked"], true);
        assert_eq!(self.project().color_bible_rev, Some(1));
    }

    pub fn build_masks(&self, mono_pages: usize) {
        for (i, page) in self.project().pages.iter().take(mono_pages).enumerate() {
            let id = page.page_id.as_str();
            let built = self.ok([
                "masks",
                "build",
                "--project",
                self.project_arg(),
                "--page",
                id,
            ]);
            assert_eq!(built[0]["masks"]["revision"], 1);
            self.resolve_masks(id, &format!("character-{}", i + 1));
        }
    }

    pub fn resolve_masks(&self, id: &str, character: &str) {
        let inspected = self.ok([
            "masks",
            "inspect",
            "--project",
            self.project_arg(),
            "--page",
            id,
        ]);
        let masks: MaskSet = serde_json::from_value(inspected[0]["masks"].clone()).unwrap();
        let mut regions: RegionEvidence =
            serde_json::from_value(inspected[0]["regions"].clone()).unwrap();
        assert!(!regions.regions.is_empty());
        let bible: ColorBible = read(self.work.join("color-bible.json"));
        let srgb = bible
            .characters
            .iter()
            .find(|c| c.character_id == character)
            .unwrap()
            .swatches["cloth.base"]
            .srgb;
        for region in &mut regions.regions {
            region.resolved = true;
            region.character_id = Some(character.into());
            region.state_id = Some("default".into());
            region.swatch_key = Some("cloth.base".into());
            region.srgb = Some(srgb);
        }
        let plane = |p: &colorizer_ir::RelativeWorkPath| {
            image::open(self.work.join(p.as_str()))
                .unwrap()
                .into_luma8()
                .into_raw()
        };
        write(
            self.temp.path().join("mask override.json"),
            &json!({"width":masks.width,"height":masks.height,
            "p":plane(&masks.p_relpath),"e":plane(&masks.e_relpath),"u":plane(&masks.u_relpath),"a":plane(&masks.a_relpath),"regions":regions.regions}),
        );
        let revised = self.ok([
            "masks",
            "revise",
            "--project",
            self.project_arg(),
            "--page",
            id,
            "--override",
            "mask override.json",
        ]);
        assert_eq!(revised[0]["masks"]["revision"], masks.revision + 1);
    }

    pub fn compose(&self) -> Value {
        self.ok([
            "compose",
            "--project",
            self.project_arg(),
            "--device",
            "cpu",
        ])
    }

    pub fn review(&self) {
        let qa = self.ok(["qa", "check", "--project", self.project_arg()]);
        assert!(
            qa.as_array().unwrap().iter().all(|r| r["passed"] == true),
            "{qa}"
        );
        self.review_current_qa();
    }

    pub fn review_current_qa(&self) {
        let packs: Vec<ReviewPack> =
            serde_json::from_value(self.ok(["qa", "review-pack", "--project", self.project_arg()]))
                .unwrap();
        let root = WorkRoot::open(self.temp.path().join("Story 色")).unwrap();
        let project = self.project();
        let mut entries = Vec::new();
        for pack in &packs {
            assert!(pack.items.iter().any(|i| i.item_id == "full_page"));
            for item in &pack.items {
                entries.push(
                    review_entry(
                        &project,
                        &root,
                        &pack.page_id,
                        &ReviewPass {
                            run_id: "fixture-review",
                            item_id: &item.item_id,
                            mode: ReviewMode::IndependentAgent,
                            worker_id: Some("fixture-reviewer"),
                        },
                    )
                    .unwrap(),
                );
            }
        }
        write(
            self.temp.path().join("ledger-input.json"),
            &ReviewLedger {
                schema_version: 1,
                run_id: "fixture-review".into(),
                entries,
            },
        );
        let receipt = self.ok([
            "qa",
            "verify-review",
            "--project",
            self.project_arg(),
            "--ledger",
            "ledger-input.json",
        ]);
        assert_eq!(
            receipt["entries"].as_array().unwrap().len(),
            packs.iter().map(|p| p.items.len()).sum::<usize>()
        );
        assert!(self.work.join("review/ledger.json").is_file());
    }
}
