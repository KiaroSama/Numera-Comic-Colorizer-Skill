use super::*;

/// Exercise the style gate independently of alpha preservation and ink QA.
pub(super) fn check_style_alpha() {
    for max in [255u16, u16::MAX] {
        for alpha in [0, 1, max] {
            for cyan in [false, true] {
                let mut f = Fixture::new();
                let pixel = |x, y| {
                    if x == 0 {
                        [0, 0, 0, max]
                    } else if x == 6 && y == 4 {
                        // Manual coverage remains positive at the sample. Its
                        // hidden RGB must not become a native style violation.
                        let red = if cyan { 128 * (max / 255) } else { max };
                        [red, max, max, alpha]
                    } else {
                        [max; 4]
                    }
                };
                let source = if max == 255 {
                    image::DynamicImage::ImageRgba8(RgbaImage::from_fn(12, 8, |x, y| {
                        Rgba(pixel(x, y).map(|v| v as u8))
                    }))
                } else {
                    image::DynamicImage::ImageRgba16(ImageBuffer::from_fn(12, 8, |x, y| {
                        Rgba(pixel(x, y))
                    }))
                };
                f.set_source(&source);
                f.write_scene_inputs(false, Some(0), [255; 3], &[]);
                let bytes = fs::read(f.root.path().join("style-lock.json")).unwrap();
                let mut style: StyleLock = serde_json::from_slice(&bytes).unwrap();
                style.saturation_range = [0.0, 0.1];
                style.content_sha256 = style.calculate_digest().unwrap();
                f.write("style-lock.json", &style);
                source.save(f.rendered()).unwrap();
                f.refresh_author();
                let qa = f.qa();
                assert_eq!(qa.protected_changed_pixels, 0);
                assert!(!codes(&qa).contains(&DefectCode::StaleReceipt));
                assert_eq!(
                    codes(&qa).contains(&DefectCode::StyleDrift),
                    cyan && alpha != 0,
                    "depth max {max}, alpha {alpha}, cyan {cyan}: {:?}",
                    qa.hard_gate_failures
                );
            }
        }
    }
}

#[test]
fn reg_review_protected_crop_locates_editable_alpha_change() {
    let mut f = Fixture::new();
    let source = RgbaImage::from_fn(192, 8, |x, _| {
        if x == 0 {
            Rgba([0, 0, 0, 255])
        } else {
            Rgba([255, 255, 255, 255])
        }
    });
    f.set_source(&image::DynamicImage::ImageRgba8(source.clone()));
    f.write_inputs(false);
    let mut output = source;
    output.put_pixel(191, 4, Rgba([255, 255, 255, 254]));
    output.save(f.rendered()).unwrap();
    f.refresh_author();

    let report = f.qa();
    assert_eq!(report.protected_changed_pixels, 1);
    assert!(codes(&report).contains(&DefectCode::ProtectedPixelChanged));
    let pack = build_review_pack(&f.project, &f.root, &f.id, &report).unwrap();
    let crop = pack
        .items
        .iter()
        .find(|item| item.item_id == "flag-0001")
        .unwrap();
    assert_eq!(crop.bounds, [96, 0, 96, 8]);
}
