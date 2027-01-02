use std::{fs, path::PathBuf};

#[test]
fn mirrored_ink_uses_permitted_colored_contrast() {
    let swatch = [230, 150, 100];
    let mut failures = Vec::new();
    for ink_x in [0, 11] {
        let mut f = Fixture::new();
        let source = RgbaImage::from_fn(12, 8, |x, _| {
            Rgba(if x == ink_x { [0, 0, 0, 255] } else { [255; 4] })
        });
        f.set_source(&source.into());
        f.write_scene_inputs(false, Some(ink_x), swatch, &[]);
        let mut render = RgbaImage::from_fn(12, 8, |x, _| {
            Rgba(if x == ink_x {
                [0, 0, 0, 255]
            } else {
                [230, 150, 100, 255]
            })
        });
        render.save(f.rendered()).unwrap();
        f.refresh_author();
        let qa = f.qa();
        assert!(qa.passed, "{ink_x}: {:?}", qa.hard_gate_failures);
        for y in 0..8 {
            render.put_pixel(ink_x, y, Rgba([220, 140, 90, 255]));
        }
        render.save(f.rendered()).unwrap();
        f.refresh_author();
        let qa = f.qa();
        assert!(!qa.passed);
        let finding = qa
            .hard_gate_failures
            .into_iter()
            .find(|f| f.code == DefectCode::InkDetailLost)
            .unwrap();
        failures.push(finding);
    }
    assert_eq!(failures[0], failures[1]);
}

#[test]
fn same_swatch_renders_differently_in_two_scenes_and_passes_qa() {
    use colorcore_rs::{
        BitDepth, CanonicalImage, ComposeOptions, CpuComputeKernel, RegionColorPlan,
        build_region_flat_field, compose_page,
    };
    use colorizer_ir::SceneLightingOverride;
    let lighting = [
        SceneLightingOverride {
            scene_id: "warm".into(),
            page_ids: vec![PageId::new("warm-page").unwrap()],
            tint_srgb: Some([255, 230, 210]),
            temperature_bias: 0.5,
            saturation_multiplier: 1.15,
        },
        SceneLightingOverride {
            scene_id: "cool".into(),
            page_ids: vec![PageId::new("cool-page").unwrap()],
            tint_srgb: Some([210, 230, 255]),
            temperature_bias: -0.5,
            saturation_multiplier: 0.85,
        },
    ];
    let scene = SceneContext {
        revision: 0,
        overrides: lighting.to_vec(),
    };
    let swatch = [230, 150, 100];
    let mut renders = Vec::new();
    for page_id in ["warm-page", "cool-page"] {
        let f = Fixture::for_page(page_id);
        f.write_scene_inputs(false, Some(0), swatch, &lighting);
        let source = image::open(f.root.path().join("source/p1.png"))
            .unwrap()
            .into_rgba8();
        let source = CanonicalImage::new(12, 8, BitDepth::Rgba8, source.into_raw()).unwrap();
        let plane = |name| image::open(f.root.path().join(format!("masks/{name}.png"))).unwrap();
        let masks = MaskBuffers {
            width: 12,
            height: 8,
            p: plane("p").into_luma8().into_raw(),
            e: plane("e").into_luma8().into_raw(),
            u: plane("u").into_luma8().into_raw(),
            a: plane("a").into_luma8().into_raw(),
            r: plane("r").into_luma16().into_raw(),
        };
        let color =
            colorizer_review::scene_region_color(swatch, scene.lighting_for(&f.id).unwrap());
        let plan = RegionColorPlan {
            regions: [(1, color)].into(),
        };
        let field = build_region_flat_field(&masks, &plan).unwrap();
        let render = compose_page(
            &source,
            &masks,
            &field,
            &ComposeOptions::default(),
            &CpuComputeKernel,
        )
        .unwrap()
        .image;
        RgbaImage::from_raw(12, 8, render.bytes().to_vec())
            .unwrap()
            .save(f.rendered())
            .unwrap();
        f.refresh_author();
        let qa = f.qa();
        assert!(qa.passed, "{page_id}: {:?}", qa.hard_gate_failures);
        renders.push(render.pixel_bytes(1).to_vec());
    }
    assert_ne!(renders[0], renders[1]);
}

#[test]
fn black_fill_erasing_gray_ramp_fails_qa() {
    let mut f = Fixture::new();
    let source = RgbaImage::from_fn(12, 8, |x, _| {
        let y = if x == 0 { 0 } else { 140 + 8 * x as u8 };
        Rgba([y, y, y, 255])
    });
    f.set_source(&source.into());
    f.write_scene_inputs(false, Some(0), [0; 3], &[]);
    RgbaImage::from_pixel(12, 8, Rgba([0, 0, 0, 255]))
        .save(f.rendered())
        .unwrap();
    f.refresh_author();
    let qa = f.qa();
    assert!(!qa.passed);
    for code in [DefectCode::ScreentoneChanged, DefectCode::InkDetailLost] {
        assert!(
            qa.hard_gate_failures.iter().any(|f| f.code == code),
            "{code:?}: {:?}",
            qa.hard_gate_failures
        );
    }
}

#[test]
fn local_shading_erasure_blocks_export() {
    let mut f = Fixture::new();
    let swatch = [203, 170, 149];
    let factor = swatch.map(srgb_u8_to_linear);
    let tone = |x: u32| {
        if x < 96 {
            0.4 + 0.1 * x as f32 / 95.0
        } else {
            0.5 + 0.4 * (x - 96) as f32 / 287.0
        }
    };
    let rgba = |rgb: [f32; 3]| {
        let [r, g, b] = rgb.map(|v| (linear_to_srgb_f32(v) * 65_535.0).round() as u16);
        Rgba([r, g, b, u16::MAX])
    };
    let source = ImageBuffer::from_fn(384, 8, |x, _| rgba([tone(x); 3]));
    f.set_source(&source.into());
    f.write_scene_inputs(false, None, swatch, &[]);

    let preserved = ImageBuffer::from_fn(384, 8, |x, _| {
        let t = x as f32 / 383.0;
        rgba(
            [
                factor[0] * (0.97 + 0.06 * t),
                factor[1],
                factor[2] * (1.04 - 0.08 * t),
            ]
            .map(|c| c * tone(x)),
        )
    });
    preserved.save(f.rendered()).unwrap();
    f.refresh_author();
    let qa = f.qa();
    assert!(qa.passed, "{:?}", qa.hard_gate_failures);

    let flattened = ImageBuffer::from_fn(384, 8, |x, _| {
        rgba(factor.map(|c| c * if x < 96 { 0.45 } else { tone(x) }))
    });
    flattened.save(f.rendered()).unwrap();
    f.refresh_author();
    let qa = f.qa();
    assert!(!qa.passed);
    assert!(
        qa.hard_gate_failures
            .iter()
            .any(|f| f.code == DefectCode::CropAlignmentFailed
                && f.severity == colorizer_ir::FindingSeverity::HardFail),
        "{:?}",
        qa.hard_gate_failures
    );
}

use colorcore_rs::{MaskBuffers, linear_to_srgb_f32, relative_luminance, srgb_u8_to_linear};
use colorizer_ir::{
    CharacterState, ColorBible, ColorLayer, ColorMode, ColorSwatch, DefectCode, MaskCoverageStats,
    MaskSet, Page, PageClassification, PageId, Project, RelativeWorkPath, ReviewLedger, ReviewMode,
    ReviewStatus, SceneContext, Sha256Digest, SourceKind, SourceSpec, StageRole, StyleLock,
    StyleMode, WorkRoot,
};
use colorizer_review::{
    QaPolicy, RegionEvidence, RequiredRegion, ReviewPass, build_render_evidence, build_review_pack,
    check_page, layer_digest, mask_digest, publication_gate, record_review, review_entry,
    review_receipt, verify_review, write_region_evidence, write_render_evidence,
};
use image::{GrayImage, ImageBuffer, Luma, Rgba, RgbaImage};

struct Fixture {
    base: PathBuf,
    root: WorkRoot,
    project: Project,
    id: PageId,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

impl Fixture {
    fn new() -> Self {
        Self::for_page("p1")
    }

    fn for_page(page_id: &str) -> Self {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let base = loop {
            let base = std::env::temp_dir().join(format!(
                "review test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&base) {
                Ok(()) => break base,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
                Err(e) => panic!("fixture directory: {e}"),
            }
        };
        let root = WorkRoot::create(&base).unwrap();
        let id = PageId::new(page_id).unwrap();
        let mut project = Project::new(
            "test-project",
            SourceSpec {
                kind: SourceKind::SingleImage,
                original_name: "one.png".into(),
                page_count: 1,
                chapter_metadata: None,
            },
            "1.0.0",
        )
        .unwrap();
        let mut img = RgbaImage::from_pixel(12, 8, Rgba([255, 255, 255, 255]));
        for y in 0..8 {
            img.put_pixel(0, y, Rgba([0, 0, 0, 255]));
        }
        img.save(root.path().join("originals/one.png")).unwrap();
        img.save(root.path().join("source/p1.png")).unwrap();
        img.save(root.path().join(format!("rendered/{id}.png")))
            .unwrap();
        let digest = Sha256Digest::from_file(root.path().join("source/p1.png")).unwrap();
        project.pages.push(Page {
            page_id: id.clone(),
            source_order: 0,
            display_name: "one".into(),
            original_relpath: rel("originals/one.png"),
            original_sha256: digest.clone(),
            canonical_relpath: rel("source/p1.png"),
            canonical_sha256: digest,
            width: 12,
            height: 8,
            bit_depth: 8,
            has_alpha: true,
            exif_orientation: None,
            icc_policy: "srgb".into(),
            pdf_transform: None,
            is_spread: false,
            classification: PageClassification::Monochrome,
            color_pixel_ratio: 0.0,
            mask_rev: Some(1),
            layer_rev: Some(1),
            rendered_rev: Some(1),
            review_rev: None,
        });
        project.color_bible_rev = Some(1);
        project.style_lock_rev = Some(1);
        project.scene_context_rev = Some(0);
        let fixture = Self {
            base,
            root,
            project,
            id,
        };
        fixture.write_inputs(false);
        fixture.refresh_author();
        fixture
    }

    fn set_source(&mut self, source: &image::DynamicImage) {
        source
            .save(self.root.path().join("originals/one.png"))
            .unwrap();
        let path = self.root.path().join("source/p1.png");
        source.save(&path).unwrap();
        let digest = Sha256Digest::from_file(path).unwrap();
        let page = &mut self.project.pages[0];
        page.canonical_sha256 = digest.clone();
        page.original_sha256 = digest;
        (page.width, page.height) = (source.width(), source.height());
        page.bit_depth = source.color().bits_per_pixel() as u8 / 4;
    }

    fn write_inputs(&self, all_protected: bool) {
        self.write_scene_inputs(all_protected, Some(0), [255; 3], &[]);
    }

    fn write_scene_inputs(
        &self,
        all_protected: bool,
        ink_x: Option<u32>,
        swatch: [u8; 3],
        lighting: &[colorizer_ir::SceneLightingOverride],
    ) {
        let page = &self.project.pages[0];
        let (width, height) = (page.width, page.height);
        let pixels = width * height;
        let n = pixels as usize;
        let mut masks = MaskBuffers {
            width,
            height,
            p: vec![0; n],
            e: vec![255; n],
            u: vec![0; n],
            a: vec![255; n],
            r: vec![1; n],
        };
        for i in 0..n {
            if Some(i as u32 % width) == ink_x || all_protected {
                masks.p[i] = 255;
                masks.e[i] = 0;
                masks.a[i] = 0;
                masks.r[i] = 0;
            }
        }
        let protected = if all_protected {
            pixels
        } else {
            u32::from(ink_x.is_some()) * height
        };
        let coverage = MaskCoverageStats {
            total_pixels: pixels.into(),
            protected_pixels: protected.into(),
            editable_pixels: (pixels - protected).into(),
            uncertain_pixels: 0,
            protected_ratio: protected as f32 / pixels as f32,
            editable_ratio: (pixels - protected) as f32 / pixels as f32,
            uncertain_ratio: 0.0,
        };
        for (name, pixels) in [
            ("p", &masks.p),
            ("e", &masks.e),
            ("u", &masks.u),
            ("a", &masks.a),
        ] {
            GrayImage::from_raw(width, height, pixels.clone())
                .unwrap()
                .save(self.root.path().join(format!("masks/{name}.png")))
                .unwrap();
        }
        ImageBuffer::<Luma<u16>, _>::from_raw(width, height, masks.r.clone())
            .unwrap()
            .save(self.root.path().join("masks/r.png"))
            .unwrap();
        let ms = MaskSet {
            schema_version: 1,
            page_id: self.id.clone(),
            revision: 1,
            source_sha256: page.canonical_sha256.clone(),
            width,
            height,
            p_relpath: rel("masks/p.png"),
            auto_p_relpath: None,
            e_relpath: rel("masks/e.png"),
            u_relpath: rel("masks/u.png"),
            a_relpath: rel("masks/a.png"),
            r_relpath: rel("masks/r.png"),
            coverage,
            reviewed_artwork: None,
            mask_sha256: mask_digest(page, 1, &masks).unwrap(),
        };
        self.write(&format!("masks/{}.json", self.id), &ms);
        let regions = RegionEvidence {
            schema_version: 1,
            page_id: self.id.clone(),
            mask_rev: 1,
            mask_sha256: Some(ms.mask_sha256.clone()),
            regions: vec![RequiredRegion {
                label: 1,
                bounds: [
                    u32::from(ink_x == Some(0)),
                    0,
                    width - u32::from(ink_x.is_some()),
                    height,
                ],
                required: true,
                resolved: true,
                character_id: Some("c1".into()),
                state_id: Some("s1".into()),
                swatch_key: Some("hair.base".into()),
                srgb: Some(swatch),
            }],
            findings: vec![],
            bubble_bounds: vec![],
            text_bounds: vec![],
        };
        write_region_evidence(&self.root, &regions).unwrap();
        let chars = vec![CharacterState {
            character_id: "c1".into(),
            state_id: "s1".into(),
            aliases: vec![],
            distinguishing_features: vec![],
            anchors: vec![],
            swatches: [(
                "hair.base".into(),
                ColorSwatch {
                    materials: vec![],
                    key: "hair.base".into(),
                    srgb: swatch,
                    linear_rgb: swatch.map(srgb_u8_to_linear),
                    oklab: colorcore_rs::linear_srgb_to_oklab(swatch.map(srgb_u8_to_linear)),
                    evidence_ids: vec![],
                    version: 1,
                    status: ReviewStatus::Approved,
                },
            )]
            .into_iter()
            .collect(),
        }];
        let palette = ColorBible {
            schema_version: 1,
            revision: 1,
            locked: true,
            content_sha256: Sha256Digest::from_bytes(&serde_json::to_vec(&(1u64, &chars)).unwrap()),
            characters: chars,
        };
        self.write("color-bible.json", &palette);
        let mut style = StyleLock {
            schema_version: 1,
            revision: 1,
            mode: StyleMode::SourceTonePreserving,
            line_preservation: true,
            saturation_range: [0.0, 1.0],
            temperature_bias: 0.0,
            shading_policy: "source".into(),
            texture_policy: "source".into(),
            highlight_policy: "source".into(),
            background_policy: "source".into(),
            calibration_pages: vec![self.id.clone()],
            content_sha256: Sha256Digest::from_bytes(b"placeholder"),
        };
        style.content_sha256 = style.calculate_digest().unwrap();
        self.write("style-lock.json", &style);
        self.write(
            "scene-context.json",
            &SceneContext {
                revision: 0,
                overrides: lighting.to_vec(),
            },
        );
        fs::write(self.root.path().join("layers/p1.field"), b"field bytes").unwrap();
        let mut layer = ColorLayer {
            page_id: self.id.clone(),
            revision: page.layer_rev.unwrap(),
            mode: ColorMode::RegionFlat,
            algorithm_version: colorcore_rs::COMPOSE_ALGORITHM_VERSION.into(),
            source_sha256: page.canonical_sha256.clone(),
            mask_rev: 1,
            palette_rev: 1,
            style_rev: 1,
            scene_rev: 0,
            field_relpath: rel("layers/p1.field"),
            alpha_relpath: rel("masks/a.png"),
            layer_sha256: Sha256Digest::from_bytes(b"placeholder"),
        };
        layer.layer_sha256 = layer_digest(&self.root, &layer).unwrap();
        self.write(&format!("layers/{}.json", self.id), &layer);
    }

    fn write(&self, path: &str, value: &impl serde::Serialize) {
        fs::write(
            self.root.path().join(path),
            serde_json::to_vec_pretty(value).unwrap(),
        )
        .unwrap();
    }
    fn rendered(&self) -> PathBuf {
        self.root.path().join(format!("rendered/{}.png", self.id))
    }
    fn refresh_author(&self) {
        let mut record = build_render_evidence(
            &self.project,
            &self.root,
            &self.id,
            "repairer",
            vec!["author".into()],
            None,
        )
        .unwrap();
        record.authored_utc = "2020-01-01T00:00:00Z".into();
        write_render_evidence(&self.root, &record).unwrap();
    }
    fn qa(&self) -> colorizer_ir::QaReport {
        check_page(
            &self.project,
            &self.root,
            &self.id,
            &QaPolicy::builtin().unwrap(),
        )
        .unwrap()
    }
    fn pack(&self) -> colorizer_review::ReviewPack {
        build_review_pack(&self.project, &self.root, &self.id, &self.qa()).unwrap()
    }
    fn entry(
        &self,
        mode: ReviewMode,
        worker_id: Option<&str>,
    ) -> colorizer_ir::ColorizerResult<colorizer_ir::ReviewEntry> {
        review_entry(
            &self.project,
            &self.root,
            &self.id,
            &ReviewPass {
                run_id: "test-run",
                item_id: "full_page",
                mode,
                worker_id,
            },
        )
    }
}
fn rel(path: &str) -> RelativeWorkPath {
    RelativeWorkPath::new(path).unwrap()
}
fn codes(report: &colorizer_ir::QaReport) -> Vec<DefectCode> {
    report.hard_gate_failures.iter().map(|e| e.code).collect()
}
fn ledger(entries: Vec<colorizer_ir::ReviewEntry>) -> ReviewLedger {
    ReviewLedger {
        schema_version: 1,
        run_id: "test-run".into(),
        entries,
    }
}

#[path = "support/protected_review.rs"]
mod protected_review;

#[test]
fn publication_and_review_retain_the_same_workspace_lock() {
    let f = Fixture::new();
    f.pack();
    let approved = ledger(vec![f.entry(ReviewMode::SequentialRolePass, None).unwrap()]);
    let lock = f.root.lock().unwrap();
    colorizer_review::record_review_with_lock(&f.root, &approved, &lock).unwrap();
    let receipt = colorizer_review::review_receipt_with_lock(&f.project, &f.root, &lock).unwrap();
    assert_eq!(receipt.entries, approved.entries);
    assert!(
        colorizer_review::publication_gate_with_lock(&f.project, &f.root, &lock)
            .unwrap()
            .allowed
    );
    assert!(matches!(
        f.root.lock(),
        Err(colorizer_ir::ColorizerError::LockHeld(_))
    ));
    let other = Fixture::new();
    assert!(colorizer_review::record_review_with_lock(&other.root, &approved, &lock).is_err());
    assert!(!other.root.path().join("review/ledger.json").exists());
    assert!(
        colorizer_review::publication_gate_with_lock(&other.project, &other.root, &lock).is_err()
    );
    assert!(
        colorizer_review::review_receipt_with_lock(&other.project, &other.root, &lock).is_err()
    );
}

#[test]
fn checked_in_policy_is_exactly_the_builtin_policy() {
    let text = include_str!("../../../config/qa-policy.json");
    let policy = QaPolicy::from_json(text.as_bytes()).unwrap();
    assert_eq!(policy, QaPolicy::builtin().unwrap());
    assert_eq!(policy.defects.len(), 15);
    let changed = text.replace("\"value\": 0,", "\"value\": 1,");
    assert!(QaPolicy::from_json(changed.as_bytes()).is_err());
}

#[test]
fn source_mutation_and_protected_pixel_changes_are_hard_failures() {
    let f = Fixture::new();
    let mut output = image::open(f.rendered()).unwrap().into_rgba8();
    output.put_pixel(0, 0, Rgba([1, 0, 0, 255]));
    output.save(f.rendered()).unwrap();
    let report = f.qa();
    assert_eq!(report.protected_changed_pixels, 1);
    assert!(codes(&report).contains(&DefectCode::ProtectedPixelChanged));
    assert!(!report.passed);
    fs::write(f.root.path().join("originals/one.png"), b"altered").unwrap();
    assert_eq!(codes(&f.qa()), [DefectCode::SourceMutated]);
}

#[test]
fn detects_a_same_luminance_chromatic_edge() {
    let f = Fixture::new();
    let (red, green) = ([255, 0, 0], [0, 148, 0]);
    let luma = |p: [u8; 3]| relative_luminance(p.map(srgb_u8_to_linear));
    assert!((luma(red) - luma(green)).abs() < 0.004);
    let mut output = image::open(f.rendered()).unwrap().into_rgba8();
    for y in 0..8 {
        for x in 1..12 {
            let [r, g, b] = if x < 6 { red } else { green };
            output.put_pixel(x, y, Rgba([r, g, b, 255]));
        }
    }
    output.save(f.rendered()).unwrap();
    f.refresh_author();
    assert!(codes(&f.qa()).contains(&DefectCode::NewChromaContour));
}

#[test]
fn mandatory_artwork_cannot_be_painted_out_of_the_editable_mask() {
    let f = Fixture::new();
    f.write_inputs(true);
    f.refresh_author();
    let report = f.qa();
    assert_eq!(report.protected_changed_pixels, 0);
    assert!(codes(&report).contains(&DefectCode::RegionUnresolved));
    assert!(!publication_gate(&f.project, &f.root).unwrap().allowed);
}

#[test]
fn mandatory_artwork_must_have_nonzero_native_source_alpha() {
    for (depth, alpha) in [
        (8, 0u16), (8, 1), (8, 255), (16, 0), (16, 1), (16, 256), (16, 65535),
    ] {
        let mut f = Fixture::new();
        let source = if depth == 8 {
            image::DynamicImage::ImageRgba8(RgbaImage::from_fn(12, 8, |x, y| {
                Rgba(if x == 0 {
                    [0, 0, 0, 255]
                } else {
                    [
                        255,
                        255,
                        255,
                        if x == 1 && y == 0 { alpha as u8 } else { 0 },
                    ]
                })
            }))
        } else {
            image::DynamicImage::ImageRgba16(ImageBuffer::from_fn(12, 8, |x, y| {
                Rgba(if x == 0 {
                    [0, 0, 0, 65535u16]
                } else {
                    [
                        65535,
                        65535,
                        65535,
                        if x == 1 && y == 0 { alpha } else { 0 },
                    ]
                })
            }))
        };
        f.set_source(&source);
        f.write_scene_inputs(false, Some(0), [255; 3], &[]);
        source.save(f.rendered()).unwrap();
        f.refresh_author();
        let report = f.qa();
        assert_eq!(
            report.hard_gate_failures.iter().any(|finding| {
                finding.code == DefectCode::RegionUnresolved
                    && finding.region_id.as_ref().is_some_and(|id| id.as_str() == "1")
            }),
            alpha == 0,
            "depth {depth}, alpha {alpha}: {report:?}"
        );
    }
}

#[test]
fn comparison_pack_requires_full_page_even_without_flags() {
    let f = Fixture::new();
    assert!(f.qa().passed);
    let pack = f.pack();
    assert_eq!(pack.items.len(), 1);
    assert_eq!(pack.items[0].item_id, "full_page");
    assert_eq!(pack.review_pack_sha256, f.pack().review_pack_sha256);
    for (file, size) in [
        ("comparison.png", (24, 8)),
        ("mask-overlay.png", (12, 8)),
        ("difference.png", (12, 8)),
        ("swatches.png", (24, 24)),
        ("protected-boundary.png", (24, 8)),
        ("protected-boundary-2x.png", (48, 16)),
    ] {
        let path = f.root.path().join("review/p1").join(file);
        let img = image::open(&path).unwrap();
        assert_eq!((img.width(), img.height()), size);
        assert_eq!(pack.files[file], Sha256Digest::from_file(path).unwrap());
    }
    record_review(&f.root, &ledger(vec![])).unwrap();
    assert!(!publication_gate(&f.project, &f.root).unwrap().allowed);
    let pass = f
        .entry(ReviewMode::SequentialRolePass, Some("repairer"))
        .unwrap();
    record_review(&f.root, &ledger(vec![pass])).unwrap();
    let receipt = review_receipt(&f.project, &f.root).unwrap();
    verify_review(&f.project, &f.root, &receipt).unwrap();
    assert!(publication_gate(&f.project, &f.root).unwrap().allowed);
}

#[test]
fn recovery_bounds_review_images_and_clears_blockers_after_restoration() {
    let mut f = Fixture::new();
    f.pack();
    let approved = ledger(vec![f.entry(ReviewMode::SequentialRolePass, None).unwrap()]);
    record_review(&f.root, &approved).unwrap();
    f.project.pages[0].review_rev = Some(1);
    let image = f.root.path().join("review/p1/comparison.png");
    let original = fs::read(&image).unwrap();
    let lock = f.root.lock().unwrap();
    let blockers = || colorizer_review::review_blockers_with_lock(&f.project, &f.root, &lock);
    let receipt = || colorizer_review::review_receipt_with_lock(&f.project, &f.root, &lock);
    assert!(blockers().unwrap().is_empty());

    fs::write(&image, [original.as_slice(), &[0]].concat()).unwrap();
    assert!(matches!(
        receipt(),
        Err(colorizer_ir::ColorizerError::BudgetExhausted(_))
    ));
    let blocked = blockers().unwrap();
    assert_eq!(blocked.len(), 1);
    assert!(blocked[&f.id].contains("comparison.png"));
    assert!(blocked[&f.id].contains("qa verify-review"));

    fs::write(&image, original).unwrap();
    for path in ["source/p1.png", "rendered/p1.png", "masks/p.png"] {
        let file = f.root.path().join(path);
        let bytes = fs::read(&file).unwrap();
        fs::write(&file, b"damaged").unwrap();
        assert!(blockers().unwrap().contains_key(&f.id));
        fs::write(file, bytes).unwrap();
        assert!(blockers().unwrap().is_empty());
    }
    assert_eq!(receipt().unwrap().entries, approved.entries);
}

#[test]
fn rejects_duplicate_unknown_and_repair_role_review_entries() {
    let f = Fixture::new();
    f.pack();
    let pass = f.entry(ReviewMode::SequentialRolePass, None).unwrap();
    assert!(record_review(&f.root, &ledger(vec![pass.clone(), pass.clone()])).is_err());
    let mut wrong = pass.clone();
    wrong.reviewer_role = StageRole::Stage5bDefectRepair;
    assert!(record_review(&f.root, &ledger(vec![wrong])).is_err());
    let mut wrong = pass.clone();
    wrong.item_id = "other-crop".into();
    record_review(&f.root, &ledger(vec![wrong])).unwrap();
    assert!(review_receipt(&f.project, &f.root).is_err());
    let mut wrong = pass;
    wrong.page_id = PageId::new("wrong-page").unwrap();
    record_review(&f.root, &ledger(vec![wrong])).unwrap();
    assert!(review_receipt(&f.project, &f.root).is_err());
}

#[test]
fn independent_review_requires_a_different_worker_and_rejects_artifact_edits() {
    let f = Fixture::new();
    f.pack();
    for worker in [None, Some("repairer"), Some("author")] {
        assert!(f.entry(ReviewMode::IndependentAgent, worker).is_err());
    }
    let approved = f
        .entry(ReviewMode::IndependentAgent, Some("reviewer"))
        .unwrap();
    record_review(&f.root, &ledger(vec![approved])).unwrap();
    let receipt = review_receipt(&f.project, &f.root).unwrap();
    let mut output = image::open(f.rendered()).unwrap().into_rgba8();
    output.put_pixel(5, 4, Rgba([250, 255, 255, 255]));
    output.save(f.rendered()).unwrap();
    assert!(verify_review(&f.project, &f.root, &receipt).is_err());
    assert!(!publication_gate(&f.project, &f.root).unwrap().allowed);
}

#[test]
fn a_repair_requires_a_fresh_stage_five_a_pass_even_when_pixels_match() {
    let mut f = Fixture::new();
    f.pack();
    let old = f.entry(ReviewMode::SequentialRolePass, None).unwrap();
    record_review(&f.root, &ledger(vec![old])).unwrap();
    let receipt = review_receipt(&f.project, &f.root).unwrap();
    f.project.pages[0].rendered_rev = Some(2);
    f.refresh_author();
    f.pack();
    assert!(verify_review(&f.project, &f.root, &receipt).is_err());
    let fresh = f
        .entry(ReviewMode::SequentialRolePass, Some("repairer"))
        .unwrap();
    record_review(&f.root, &ledger(vec![fresh])).unwrap();
    assert!(publication_gate(&f.project, &f.root).unwrap().allowed);
}

#[test]
fn only_referenced_palette_changes_invalidate_an_accepted_page() {
    let mut f = Fixture::new();
    f.pack();
    record_review(
        &f.root,
        &ledger(vec![f.entry(ReviewMode::SequentialRolePass, None).unwrap()]),
    )
    .unwrap();
    assert!(publication_gate(&f.project, &f.root).unwrap().allowed);

    let bytes = fs::read(f.root.path().join("color-bible.json")).unwrap();
    let mut palette: ColorBible = serde_json::from_slice(&bytes).unwrap();
    let mut unrelated = palette.characters[0].clone();
    unrelated.character_id = "c2".into();
    palette.characters.push(unrelated);
    for index in [1, 0] {
        palette.revision += 1;
        palette.characters[index]
            .swatches
            .get_mut("hair.base")
            .unwrap()
            .version += 1;
        palette.content_sha256 = Sha256Digest::from_bytes(
            &serde_json::to_vec(&(palette.revision, &palette.characters)).unwrap(),
        );
        f.write("color-bible.json", &palette);
        f.project.color_bible_rev = Some(palette.revision);
        let qa = check_page(&f.project, &f.root, &f.id, &QaPolicy::builtin().unwrap()).unwrap();
        let gate = publication_gate(&f.project, &f.root).unwrap();
        assert_eq!(qa.clears_hard_gates(), index == 1, "{qa:?}");
        assert_eq!(gate.allowed, index == 1, "{gate:?}");
    }
}
