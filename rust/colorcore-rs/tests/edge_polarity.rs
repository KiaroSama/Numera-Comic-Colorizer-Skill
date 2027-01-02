use colorcore_rs::*;

fn gray_image(width: u32, height: u32, samples: [u8; 2]) -> CanonicalImage {
    CanonicalImage::new(
        width,
        height,
        BitDepth::Rgba8,
        samples.into_iter().flat_map(|v| [v, v, v, 255]).collect(),
    )
    .unwrap()
}

fn masks(width: u32, height: u32, coverage: [u8; 2]) -> MaskBuffers {
    MaskBuffers {
        width,
        height,
        p: vec![0; 2],
        e: vec![1; 2],
        u: vec![0; 2],
        a: coverage.to_vec(),
        r: vec![1; 2],
    }
}

fn plan(gray: u8) -> RegionColorPlan {
    let mut plan = RegionColorPlan::default();
    plan.regions.insert(1, RegionColor::from_srgb([gray; 3]));
    plan
}

#[test]
fn modest_screentone_edge_inversion_fails_render_and_proposal_checks() {
    let t = CorrespondenceThresholds::default();
    for (w, h) in [(2, 1), (1, 2)] {
        for (samples, swapped) in [([128, 137], [137, 128]), ([137, 128], [128, 137])] {
            let source = gray_image(w, h, samples);
            let altered = gray_image(w, h, swapped);
            let masks = masks(w, h, [255; 2]);
            let plan = plan(255);
            for clean in [
                check_spatial_correspondence(&source, &source, &masks, &plan, &t).unwrap(),
                check_proposal_spatial_correspondence(&source, &source, &masks, &plan, &t).unwrap(),
            ] {
                assert!(clean.passed(), "{clean:?}");
            }
            for (damaged, expected_outliers) in [
                (
                    check_spatial_correspondence(&source, &altered, &masks, &plan, &t).unwrap(),
                    1,
                ),
                (
                    check_proposal_spatial_correspondence(&source, &altered, &masks, &plan, &t)
                        .unwrap(),
                    0,
                ),
            ] {
                assert_eq!(damaged.structure_edge_mismatches, 1, "{damaged:?}");
                assert_eq!(
                    damaged.region_color_outliers, expected_outliers,
                    "{damaged:?}"
                );
                assert!(!damaged.screentone_drift_exceeded, "{damaged:?}");
                assert!(!damaged.passed());
            }
        }
    }
}

#[test]
fn approved_different_coverage_can_change_edge_direction() {
    let source = gray_image(2, 1, [128, 137]);
    let masks = masks(2, 1, [1, 255]);
    let plan = plan(110);
    let output = compose_page(
        &source,
        &masks,
        &build_region_flat_field(&masks, &plan).unwrap(),
        &ComposeOptions::default(),
        &CpuComputeKernel,
    )
    .unwrap()
    .image;
    assert!(source.pixel_bytes(0)[0] < source.pixel_bytes(1)[0]);
    assert!(output.pixel_bytes(0)[0] > output.pixel_bytes(1)[0]);
    let report =
        check_spatial_correspondence(&source, &output, &masks, &plan, &Default::default()).unwrap();
    assert!(report.passed(), "{report:?}");
}
