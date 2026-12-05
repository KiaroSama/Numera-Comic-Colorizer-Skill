#[path = "support/flow.rs"]
#[allow(dead_code)]
mod flow;
#[path = "support/selected_material.rs"]
mod selected_material;
mod support;

use flow::{Flow, write};
use image::{Rgba, RgbaImage};
use serde_json::json;

#[test]
fn shared_image_patches_reach_only_the_assigned_page_and_native_regions() {
    let f = Flow::new(2);
    f.ok(["masks", "build", "--project", f.project_arg()]);
    let project = f.project();
    let first = &project.pages[0].page_id;
    let second = &project.pages[1].page_id;
    let mut reference = RgbaImage::from_pixel(5, 2, Rgba([255, 0, 255, 0]));
    for x in 0..4 {
        for y in 0..2 {
            reference.put_pixel(x, y, Rgba([80 + x as u8 * 25, 50, 60, 255]));
        }
    }
    reference.save(f.temp.path().join("sheet.png")).unwrap();
    let source = json!({"path":"sheet.png","crop":[0,0,5,2]});
    let extra = json!({"path":"sheet.png","crop":[0,0,1,2]});
    let part = |character, page, images| {
        json!({"character_id":character,"state_id":"summer","part":"coat",
        "images":images,"targets":[{"page_id":page,"label":1}]})
    };
    let manifest = json!({"schema_version":1,"parts":[part("a",first,vec![source.clone(),extra]),part("b",second,vec![source])]});
    write(f.temp.path().join("refs.json"), &manifest);
    let import = || {
        f.ok([
            "references",
            "character-import",
            "--project",
            f.project_arg(),
            "--manifest",
            "refs.json",
        ])
    };
    let imported = import();
    let repeated = import();
    assert_eq!(imported["proposal"], repeated["proposal"]);
    assert_eq!(
        imported["proposal"]["characters"][0]["swatches"]["coat"]["status"],
        "provisional"
    );
    f.ok(["palette", "lock", "--project", f.project_arg()]);
    let mut request: serde_json::Value = serde_json::from_str(include_str!(
        "../../../examples/host-exchange/work/host-capabilities.json"
    ))
    .unwrap();
    request["max_references"] = json!(4);
    write(f.temp.path().join("caps.json"), &request);
    let jobs = f.ok([
        "jobs",
        "prepare",
        "--project",
        f.project_arg(),
        "--capabilities",
        "caps.json",
        "--mode",
        "smooth-field",
    ]);
    for (i, expected) in ["a", "b"].iter().enumerate() {
        let job = &jobs[i];
        let binding = &job["region_mappings"][0];
        assert_eq!(binding["character_id"], *expected);
        let n = 2 - i;
        assert_eq!(job["references"].as_array().unwrap().len(), n);
        assert_eq!(binding["materials"].as_array().unwrap().len(), n);
        assert!(
            job["prompt_text"]
                .as_str()
                .unwrap()
                .contains("chroma_range")
        );
    }
    f.compose();
    let page = &project.pages[0];
    let src = image::open(f.work.join(page.canonical_relpath.as_str()))
        .unwrap()
        .into_rgba8();
    let out = image::open(f.work.join(format!("rendered/{first}.png")))
        .unwrap()
        .into_rgba8();
    let masks: colorizer_ir::MaskSet = support::read(f.work.join(format!("masks/{first}.json")));
    let editable = image::open(f.work.join(masks.e_relpath.as_str()))
        .unwrap()
        .into_luma8();
    let mut changed = 0;
    for (x, y, pixel) in src.enumerate_pixels() {
        let actual = out.get_pixel(x, y);
        assert_eq!(actual[3], pixel[3]);
        if editable.get_pixel(x, y)[0] == 0 {
            assert_eq!(actual, pixel);
        } else if actual != pixel {
            changed += 1;
            assert!(actual[0] > actual[1]);
        }
    }
    assert!(changed > 0);
}

fn single(f: &Flow, images: serde_json::Value) -> serde_json::Value {
    json!({"schema_version":1,"parts":[{"character_id":"hero","state_id":"winter","part":"hair",
        "images":images,"targets":[{"page_id":f.project().pages[0].page_id,"label":1}]}]})
}

fn submit(f: &Flow, manifest: &serde_json::Value, success: bool) -> serde_json::Value {
    write(f.temp.path().join("refs.json"), manifest);
    let output = support::run(
        f.temp.path(),
        [
            "references",
            "character-import",
            "--project",
            f.project_arg(),
            "--manifest",
            "refs.json",
        ],
    );
    assert_eq!(
        output.status.success(),
        success,
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn invalid_paths_bounds_digests_conflicts_and_assignments_leave_no_files() {
    let f = Flow::new(1);
    f.ok(["masks", "build", "--project", f.project_arg()]);
    for (name, color) in [
        ("red.png", [200, 10, 10, 255]),
        ("blue.png", [10, 10, 200, 255]),
        ("clear.png", [255, 255, 255, 0]),
    ] {
        RgbaImage::from_pixel(4, 4, Rgba(color))
            .save(f.temp.path().join(name))
            .unwrap();
    }
    let manifest = "manifests/refs.json";
    std::fs::create_dir(f.temp.path().join("manifests")).unwrap();
    write(
        f.temp.path().join(manifest),
        &single(&f, json!([{"path":"../red.png"}])),
    );
    let output = support::run(
        f.temp.path(),
        [
            "references",
            "character-import",
            "--project",
            f.project_arg(),
            "--manifest",
            manifest,
        ],
    );
    assert!(!output.status.success());
    let diagnostic: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(diagnostic["code"], "VALIDATION");
    assert!(
        diagnostic["message"]
            .as_str()
            .unwrap()
            .contains("invalid work path: expected portable UTF-8 components")
    );
    for images in [
        json!([{"path":"red.png","crop":[3,0,2,1]}]),
        json!([{"path":"red.png","crop":[4294967295u32,0,2,1]}]),
        json!([{"path":"red.png","sha256":"a".repeat(64)}]),
        json!([{"path":"clear.png"}]),
        json!([{"path":"red.png"},{"path":"blue.png"}]),
        json!([{"path":"red.png"},{"path":"red.png"}]),
    ] {
        submit(&f, &single(&f, images), false);
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            f.temp.path().join("red.png"),
            f.temp.path().join("link.png"),
        )
        .unwrap();
        submit(&f, &single(&f, json!([{"path":"link.png"}])), false);
    }
    let mut collision = single(&f, json!([{"path":"red.png"}]));
    let mut other = collision["parts"][0].clone();
    other["character_id"] = json!("sister");
    collision["parts"].as_array_mut().unwrap().push(other);
    submit(&f, &collision, false);
    assert_eq!(
        std::fs::read_dir(f.work.join("references"))
            .unwrap()
            .count(),
        0
    );
}

#[test]
fn named_replacement_revalidates_the_patch_and_invalidates_previous_jobs() {
    let f = Flow::new(1);
    f.ok(["masks", "build", "--project", f.project_arg()]);
    let ref_path = f.temp.path().join("hair.png");
    let save = |rgb: [u8; 4]| {
        RgbaImage::from_pixel(3, 3, Rgba(rgb))
            .save(&ref_path)
            .unwrap()
    };
    save([160, 50, 40, 255]);
    let mut manifest = single(&f, json!([{"path":"hair.png"}]));
    let proposed = submit(&f, &manifest, true)["proposal"].clone();
    let mut fake = proposed.clone();
    fake["characters"][0]["swatches"]["hair"]["materials"][0]["mean_luma_step"] = json!(200);
    write(f.temp.path().join("fake.json"), &fake);
    assert!(
        !support::run(
            f.temp.path(),
            [
                "palette",
                "lock",
                "--project",
                f.project_arg(),
                "--file",
                "fake.json"
            ]
        )
        .status
        .success()
    );
    f.ok(["palette", "lock", "--project", f.project_arg()]);
    f.compose();
    let mut caps: serde_json::Value = serde_json::from_str(include_str!(
        "../../../examples/host-exchange/work/host-capabilities.json"
    ))
    .unwrap();
    caps["max_references"] = json!(2);
    write(f.temp.path().join("caps.json"), &caps);
    let prepare = || {
        f.ok([
            "jobs",
            "prepare",
            "--project",
            f.project_arg(),
            "--capabilities",
            "caps.json",
            "--mode",
            "smooth-field",
        ])
    };
    let jobs = prepare();
    let job = jobs[0]["render_job_id"].as_str().unwrap();
    let attempt = || {
        support::run(
            f.temp.path(),
            [
                "jobs",
                "begin-attempt",
                "--project",
                f.project_arg(),
                "--job",
                job,
                "--capabilities",
                "caps.json",
            ],
        )
    };
    let patch = f
        .work
        .join(jobs[0]["references"][0]["relpath"].as_str().unwrap());
    let bytes = std::fs::read(&patch).unwrap();
    std::fs::write(&patch, b"changed").unwrap();
    assert!(!attempt().status.success());
    std::fs::write(&patch, bytes).unwrap();
    save([40, 90, 190, 255]);
    submit(&f, &manifest, false);
    manifest["parts"][0]["replace_existing"] = json!(true);
    submit(&f, &manifest, true);
    let proposal_path = f.work.join("references/palette-proposal.json");
    let changed = f.ok([
        "palette",
        "revise",
        "--project",
        f.project_arg(),
        "--character",
        "hero",
        "--state",
        "winter",
        "--file",
        proposal_path.to_str().unwrap(),
    ]);
    assert_eq!(
        changed["palette"]["characters"][0]["swatches"]["hair"]["version"],
        2
    );
    assert!(f.project().pages[0].rendered_rev.is_none());
    let stale: serde_json::Value = serde_json::from_slice(&attempt().stdout).unwrap();
    assert_eq!(stale["code"], "STALE_REVISION");
    assert_ne!(prepare()[0]["render_job_id"], job);
    f.compose();
    f.ok(["masks", "build", "--project", f.project_arg()]);
    assert!(
        !support::run(
            f.temp.path(),
            [
                "jobs",
                "prepare",
                "--project",
                f.project_arg(),
                "--capabilities",
                "caps.json"
            ]
        )
        .status
        .success()
    );
}

#[test]
fn legacy_palette_hash_omits_new_empty_fields() {
    let f = Flow::new(1);
    f.lock_palette(1);
    let mut legacy: serde_json::Value = support::read(f.work.join("color-bible.json"));
    let state = &mut legacy["characters"][0];
    state["anchors"] = json!([{"target_region_id":"1","reference_id":"local-page","reference_crop":[0,0,2,2],"swatch_key":"cloth.base","confidence":1.0,"verified":true}]);
    let decoded: colorizer_ir::ColorBible = serde_json::from_value(legacy.clone()).unwrap();
    let encoded: serde_json::Value =
        serde_json::from_slice(&serde_json::to_vec(&decoded).unwrap()).unwrap();
    assert_eq!(encoded, legacy);
    let bytes = serde_json::to_string(&(decoded.revision, &decoded.characters)).unwrap();
    assert!(!bytes.contains("materials") && !bytes.contains("scope"));
}

#[test]
fn coordinated_rebind_moves_two_states_releases_old_labels_and_routes_one_patch() {
    let f = Flow::new(1);
    f.ok(["masks", "build", "--project", f.project_arg()]);
    let page = &f.project().pages[0];
    let masks: colorizer_ir::MaskSet =
        support::read(f.work.join(format!("masks/{}.json", page.page_id)));
    let plane = |p: &colorizer_ir::RelativeWorkPath| {
        image::open(f.work.join(p.as_str()))
            .unwrap()
            .into_luma8()
            .into_raw()
    };
    let e = plane(&masks.e_relpath);
    let labels: Vec<_> = e
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            if v == 0 {
                0
            } else {
                1 + i % page.width as usize / 8
            }
        })
        .collect();
    let override_file = json!({"width":page.width,"height":page.height,"p":plane(&masks.p_relpath),"e":e,"u":plane(&masks.u_relpath),"a":plane(&masks.a_relpath),"r":labels});
    write(f.temp.path().join("labels.json"), &override_file);
    let revise_masks = || {
        f.ok([
            "masks",
            "revise",
            "--project",
            f.project_arg(),
            "--page",
            page.page_id.as_str(),
            "--override",
            "labels.json",
        ])
    };
    revise_masks();
    RgbaImage::from_pixel(4, 4, Rgba([180, 80, 90, 255]))
        .save(f.temp.path().join("coat.png"))
        .unwrap();
    let part = |character, label| json!({"character_id":character,"state_id":"winter","part":"coat","replace_targets":true,"images":[{"path":"coat.png"}],"targets":[{"page_id":page.page_id,"label":label}]});
    let m = |a, b| json!({"schema_version":1,"parts":[part("hero",a),part("guest",b)]});
    submit(&f, &m(1, 2), true);
    f.ok(["palette", "lock", "--project", f.project_arg()]);
    let mut caps: serde_json::Value = serde_json::from_str(include_str!(
        "../../../examples/host-exchange/work/host-capabilities.json"
    ))
    .unwrap();
    caps["max_references"] = json!(1);
    write(f.temp.path().join("caps.json"), &caps);
    let prepare = || {
        f.ok([
            "jobs",
            "prepare",
            "--project",
            f.project_arg(),
            "--mode",
            "smooth-field",
            "--capabilities",
            "caps.json",
        ])
    };
    let job = prepare()[0].clone();
    assert!(
        job["prompt_text"]
            .as_str()
            .unwrap()
            .contains("Use the verified source crop")
    );
    assert_eq!(
        job["references"][0]["relpath"],
        job["references"][1]["relpath"]
    );
    let target = &job["region_mappings"][1]["target"];
    let labels = image::open(f.work.join(target["labels_relpath"].as_str().unwrap()))
        .unwrap()
        .into_luma16();
    let seed = target["interior"].as_array().unwrap();
    assert_eq!(
        labels.get_pixel(
            seed[0].as_u64().unwrap() as u32,
            seed[1].as_u64().unwrap() as u32
        )[0],
        2
    );
    assert_eq!(target["bounds"][0], 8);
    assert_eq!(
        f.ok([
            "plan",
            "--project",
            f.project_arg(),
            "--capabilities",
            "caps.json"
        ])["route"],
        "source_conditioned_local_mask"
    );
    // Move both anchors while the original owned assignments are still present.
    submit(&f, &m(3, 4), true);
    let apply = || f.ok(["palette", "rebind-materials", "--project", f.project_arg()]);
    apply();
    let evidence: colorizer_review::RegionEvidence =
        support::read(f.work.join(format!("masks/{}.regions.json", page.page_id)));
    assert_eq!(
        evidence
            .regions
            .iter()
            .filter(|r| r.resolved)
            .map(|r| r.label)
            .collect::<Vec<_>>(),
        vec![3, 4]
    );
    // Retain the same manual swatch on a different pixel set with identical bounds and first pixel.
    // Label 4 retains its former pixel set even though the overall label raster changes.
    let mut edited = override_file.clone();
    let row = 10 * page.width as usize;
    edited["r"][row + 19] = json!(2);
    edited["regions"] = json!(
        evidence
            .regions
            .iter()
            .filter(|r| r.resolved)
            .collect::<Vec<_>>()
    );
    write(f.temp.path().join("labels.json"), &edited);
    revise_masks();
    submit(&f, &m(2, 1), true);
    let changed = apply();
    assert_eq!(changed["palette"]["revision"], 3);
    let rebound: colorizer_review::RegionEvidence =
        support::read(f.work.join(format!("masks/{}.regions.json", page.page_id)));
    let manual = rebound.regions.iter().find(|r| r.label == 3).unwrap();
    assert_eq!(
        manual,
        evidence.regions.iter().find(|r| r.label == 3).unwrap()
    );
    assert!(
        !rebound
            .regions
            .iter()
            .find(|r| r.label == 4)
            .unwrap()
            .resolved
    );
    assert_eq!(prepare()[0]["region_mappings"][0]["character_id"], "guest");
}

#[test]
fn character_import_preserves_an_existing_manual_swatch() {
    let f = Flow::new(1);
    f.lock_palette(1);
    f.ok(["masks", "build", "--project", f.project_arg()]);
    let before = std::fs::read(f.work.join("color-bible.json")).unwrap();
    RgbaImage::from_pixel(3, 3, Rgba([20, 30, 140, 255]))
        .save(f.temp.path().join("outfit.png"))
        .unwrap();
    let mut manifest = single(&f, json!([{"path":"outfit.png"}]));
    let part = &mut manifest["parts"][0];
    part["character_id"] = json!("character-1");
    part["state_id"] = json!("default");
    part["part"] = json!("cloth.base");
    part["replace_existing"] = json!(true);
    submit(&f, &manifest, false);
    assert_eq!(
        before,
        std::fs::read(f.work.join("color-bible.json")).unwrap()
    );
}

#[test]
fn material_host_exchange_accepts_source_geometry_and_rejects_a_redrawn_line() {
    for redraw in [false, true] {
        let f = Flow::new(1);
        f.ok(["masks", "build", "--project", f.project_arg()]);
        RgbaImage::from_pixel(3, 3, Rgba([160, 90, 75, 255]))
            .save(f.temp.path().join("coat.png"))
            .unwrap();
        submit(&f, &single(&f, json!([{"path":"coat.png"}])), true);
        f.ok(["palette", "lock", "--project", f.project_arg()]);
        f.compose();
        let page = &f.project().pages[0];
        let rendered = f.work.join(format!("rendered/{}.png", page.page_id));
        let prior = std::fs::read(&rendered).unwrap();
        let mut cap: serde_json::Value = serde_json::from_str(include_str!(
            "../../../examples/host-exchange/work/host-capabilities.json"
        ))
        .unwrap();
        cap["max_references"] = json!(1);
        write(f.temp.path().join("caps.json"), &cap);
        let jobs = f.ok([
            "jobs",
            "prepare",
            "--project",
            f.project_arg(),
            "--mode",
            "smooth-field",
            "--capabilities",
            "caps.json",
        ]);
        let job = jobs[0]["render_job_id"].as_str().unwrap();
        let attempt = f.ok([
            "jobs",
            "begin-attempt",
            "--project",
            f.project_arg(),
            "--capabilities",
            "caps.json",
            "--job",
            job,
        ]);
        let mut output = image::open(&rendered).unwrap().into_rgba8();
        if redraw {
            for y in 4..20 {
                output.put_pixel(10, y, Rgba([0, 0, 0, 255]));
            }
        }
        let dest = f.work.join("candidates/material-output.png");
        output.save(&dest).unwrap();
        write(
            f.temp.path().join("result.json"),
            &json!({"schema_version":1,"render_job_id":job,"attempt_id":attempt["attempt_id"],"outcome":"succeeded","artifacts":[{"role":"color_proposal","relpath":"candidates/material-output.png","format":"png","width":page.width,"height":page.height,"is_original":true,"sha256":colorizer_ir::Sha256Digest::from_file(&dest).unwrap()}]}),
        );
        f.ok([
            "jobs",
            "ingest",
            "--project",
            f.project_arg(),
            "--result",
            "result.json",
        ]);
        let result = support::run(
            f.temp.path(),
            [
                "compose",
                "--project",
                f.project_arg(),
                "--mode",
                "smooth-field",
                "--device",
                "cpu",
            ],
        );
        assert_eq!(
            result.status.success(),
            !redraw,
            "{}",
            String::from_utf8_lossy(&result.stdout)
        );
        if redraw {
            assert!(String::from_utf8_lossy(&result.stdout).contains("material candidate"));
            assert_eq!(prior, std::fs::read(rendered).unwrap());
        }
    }
}

#[test]
fn refined_regions_share_reference_bindings_across_hints_host_and_compose() {
    let f = Flow::new(1);
    let page = &f.project().pages[0];
    let id = page.page_id.as_str();
    let project = f.project_arg();
    f.ok(["masks", "build", "--project", project, "--page", id]);
    let current =
        || support::read::<colorizer_ir::MaskSet>(f.work.join(format!("masks/{id}.json")));
    let plane = |p: &colorizer_ir::RelativeWorkPath| {
        image::open(f.work.join(p.as_str())).unwrap().into_luma8()
    };
    let before = current();
    let mut e = plane(&before.e_relpath);
    let mut u = plane(&before.u_relpath);
    let mut a = plane(&before.a_relpath);
    // An uncertain divider with a one-pixel opening leaves a single connected editable region.
    for y in 0..page.height {
        if y != 14 && e.get_pixel(15, y)[0] != 0 {
            e.put_pixel(15, y, image::Luma([0]));
            u.put_pixel(15, y, image::Luma([255]));
            a.put_pixel(15, y, image::Luma([0]));
        }
    }
    let override_file = json!({"width":page.width,"height":page.height,"p":plane(&before.p_relpath).into_raw(),"e":e.into_raw(),"u":u.into_raw(),"a":a.into_raw()});
    write(f.temp.path().join("gap.json"), &override_file);
    f.ok([
        "masks",
        "revise",
        "--project",
        project,
        "--page",
        id,
        "--override",
        "gap.json",
    ]);
    let refined = f.ok([
        "masks",
        "refine",
        "--project",
        project,
        "--page",
        id,
        "--radius",
        "1",
    ]);
    assert_eq!(refined[0]["changed"], true);
    assert_eq!(
        refined[0]["regions"]["regions"].as_array().unwrap().len(),
        2
    );
    let masks = current();
    let labels_path = f.work.join(masks.r_relpath.as_str());
    let labels = image::open(&labels_path).unwrap().into_luma16();
    let label_hash = colorizer_ir::Sha256Digest::from_file(&labels_path).unwrap();
    let sides = [
        (labels.get_pixel(5, 14)[0], "mira", [185, 75, 65]),
        (labels.get_pixel(25, 14)[0], "ren", [65, 85, 185]),
    ];
    assert_ne!(sides[0].0, sides[1].0);
    let mut parts = Vec::new();
    for (label, character, [r, g, b]) in sides {
        let name = format!("{character}.png");
        RgbaImage::from_pixel(3, 3, Rgba([r, g, b, 255]))
            .save(f.temp.path().join(&name))
            .unwrap();
        parts.push(json!({"character_id":character,"state_id":"winter","part":"coat","images":[{"path":name}],"targets":[{"page_id":id,"label":label}]}));
    }
    submit(&f, &json!({"schema_version":1,"parts":parts}), true);
    f.ok(["palette", "lock", "--project", project]);
    let hints = f.ok(["masks", "hints", "--project", project, "--page", id]);
    assert_eq!(hints["mask_sha256"], json!(masks.mask_sha256));
    assert_eq!(hints["coverage"]["unhinted_active_pixels"], 0);
    let mut caps: serde_json::Value = serde_json::from_str(include_str!(
        "../../../examples/host-exchange/work/host-capabilities.json"
    ))
    .unwrap();
    caps["max_references"] = json!(2);
    write(f.temp.path().join("caps.json"), &caps);
    let job = &f.ok([
        "jobs",
        "prepare",
        "--project",
        project,
        "--capabilities",
        "caps.json",
        "--mode",
        "smooth-field",
    ])[0];
    assert_eq!(job["mask_rev"], masks.revision);
    assert_eq!(job["palette_rev"], hints["palette_rev"]);
    for (label, character, rgb) in sides {
        let hint = hints["hints"]
            .as_array()
            .unwrap()
            .iter()
            .find(|h| h["region_id"] == label)
            .unwrap();
        let mapping = job["region_mappings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["target"]["label"] == label)
            .unwrap();
        for field in ["character_id", "state_id", "swatch_key", "srgb"] {
            assert_eq!(mapping[field], hint[field]);
        }
        assert_eq!(mapping["character_id"], character);
        assert_eq!(mapping["srgb"], json!(rgb));
        assert_eq!(mapping["target"]["labels_relpath"], json!(masks.r_relpath));
        assert_eq!(mapping["target"]["labels_sha256"], json!(label_hash));
        for point in [&hint["xy"], &mapping["target"]["interior"]] {
            assert_eq!(
                labels.get_pixel(
                    point[0].as_u64().unwrap() as u32,
                    point[1].as_u64().unwrap() as u32
                )[0],
                label
            );
        }
    }
    f.compose();
    let src = image::open(f.work.join(page.canonical_relpath.as_str()))
        .unwrap()
        .into_rgba8();
    let output = image::open(f.work.join(format!("rendered/{id}.png")))
        .unwrap()
        .into_rgba8();
    let protected = plane(&masks.p_relpath);
    let uncertain = plane(&masks.u_relpath);
    let editable = plane(&masks.e_relpath);
    assert_eq!(src.dimensions(), output.dimensions());
    assert!(uncertain.get_pixel(15, 12)[0] != 0);
    for (x, y, sample) in src.enumerate_pixels() {
        let result = output.get_pixel(x, y);
        assert_eq!(result[3], sample[3]);
        if sample[0] == 0
            || protected.get_pixel(x, y)[0] != 0
            || uncertain.get_pixel(x, y)[0] != 0
            || editable.get_pixel(x, y)[0] == 0
        {
            assert_eq!(result, sample);
        }
    }
    assert!(output.get_pixel(5, 14)[0] > output.get_pixel(5, 14)[2]);
    assert!(output.get_pixel(25, 14)[2] > output.get_pixel(25, 14)[0]);
}

#[path = "support/correspondence_handoff.rs"]
mod correspondence_handoff;
