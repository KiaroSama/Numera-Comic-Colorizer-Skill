use super::*;

pub(super) fn check_editable_mask() {
    let f = Fixture::new();
    f.write_inputs(true);
    f.refresh_author();
    let report = f.qa();
    assert_eq!(report.protected_changed_pixels, 0);
    assert!(codes(&report).contains(&DefectCode::RegionUnresolved));
    assert!(!publication_gate(&f.project, &f.root).unwrap().allowed);
}

pub(super) fn check_native_source_alpha() {
    for (depth, alpha) in [
        (8, 0u16),
        (8, 1),
        (8, 255),
        (16, 0),
        (16, 1),
        (16, 256),
        (16, 65535),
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
                    && finding
                        .region_id
                        .as_ref()
                        .is_some_and(|id| id.as_str() == "1")
            }),
            alpha == 0,
            "depth {depth}, alpha {alpha}: {report:?}"
        );
    }
}
