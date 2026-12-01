use colorcore_rs::{
    BitDepth, CanonicalImage,
    guide_projection::{GuideInputs, GuidePanel, project_guide},
};
#[test]
fn native_sixteen_bit_alpha_and_guarded_color_remain_exact() {
    let pixels = (0..4)
        .flat_map(|_| {
            [49019u16, 49017, 49013, 40111]
                .into_iter()
                .flat_map(u16::to_le_bytes)
        })
        .collect();
    let src = CanonicalImage::new(2, 2, BitDepth::Rgba16, pixels).unwrap();
    let hint = CanonicalImage::new(2, 2, BitDepth::Rgba8, [220, 180, 180, 255].repeat(4)).unwrap();
    let points = [[0., 0.], [1., 0.], [0., 1.]];
    let panels = [GuidePanel {
        bounds: [0, 0, 2, 2],
        target: points,
        donor: points,
        guide: points,
    }];
    let r = project_guide(GuideInputs {
        target: &src,
        donor: &src,
        guide: &hint,
        art: &[255, 0, 255, 255],
        target_guard: &[0, 0, 255, 0],
        donor_guard: &[0, 0, 0, 255],
        panels: &panels,
    })
    .unwrap();
    assert_eq!(r.support, [255, 0, 0, 0]);
    assert_eq!(&r.candidate.bytes()[8..], &src.bytes()[8..]);
    assert_eq!(&r.candidate.bytes()[..2], &src.bytes()[..2]);
    assert_eq!(&r.candidate.bytes()[6..8], &src.bytes()[6..8]);
}
