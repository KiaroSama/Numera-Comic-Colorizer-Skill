use super::*;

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
