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

#[test]
fn a_foreign_glyph_disappears_only_over_consistent_target_art() {
    const W: usize = 31;
    const H: usize = 17;
    let mut mark = vec![0; W * H];
    let mut paper = vec![255; W * H];
    let mut target_guard = vec![0; W * H];
    let mut target = [220, 220, 220, 255].repeat(W * H);
    let mut donor = [220, 220, 220, 255].repeat(W * H);
    for y in 4..12 {
        for x in 10..18 {
            if (12..=14).contains(&x) || y <= 5 {
                let i = y * W + x;
                mark[i] = 255;
                donor[4 * i..4 * i + 3].fill(0);
            }
        }
    }
    target_guard[8 * W + 13] = 255;
    target_guard[2 * W + 22] = 255;
    paper[5 * W + 11] = 0;
    let ink = 9 * W + 13;
    target[4 * ink..4 * ink + 3].fill(0);
    let target = CanonicalImage::new(W as u32, H as u32, BitDepth::Rgba8, target).unwrap();
    let donor = CanonicalImage::new(W as u32, H as u32, BitDepth::Rgba8, donor).unwrap();
    let pts = [[0., 0.], [30., 0.], [0., 16.]];
    let panels = [GuidePanel {
        bounds: [0, 0, W as u32, H as u32],
        target: pts,
        donor: pts,
        guide: pts,
    }];
    let apply = |split: bool, target: &CanonicalImage, art: &[u8], target_guard: &[u8]| {
        let hint = (0..W * H)
            .flat_map(|i| {
                if mark[i] != 0 {
                    [0, 0, 0, 255]
                } else if split && i % W < 13 {
                    [100, 200, 210, 255]
                } else {
                    [215, 135, 90, 255]
                }
            })
            .collect();
        let guide = CanonicalImage::new(W as u32, H as u32, BitDepth::Rgba8, hint).unwrap();
        project_guide(GuideInputs {
            target,
            donor: &donor,
            guide: &guide,
            art,
            target_guard,
            donor_guard: &mark,
            panels: &panels,
        })
        .unwrap()
    };
    let uniform = CanonicalImage::new(
        W as u32,
        H as u32,
        BitDepth::Rgba8,
        [220, 220, 220, 255].repeat(W * H),
    )
    .unwrap();
    let uninterrupted = apply(false, &uniform, &[255; W * H], &[0; W * H]);
    let unchanged_tint = uninterrupted.candidate.pixel_bytes(7 * W + 16);
    for (i, &glyph) in mark.iter().enumerate() {
        if glyph != 0 {
            assert_eq!(uninterrupted.support[i], 255);
            assert_eq!(uninterrupted.candidate.pixel_bytes(i), unchanged_tint);
        }
    }
    assert_eq!(
        uninterrupted.recovered_donor_mark_pixels,
        mark.iter().filter(|v| **v != 0).count()
    );
    let clear = apply(false, &target, &paper, &target_guard);
    let sample = clear.candidate.pixel_bytes(7 * W + 16);
    for i in [4 * W + 10, 4 * W + 16, 6 * W + 13, 11 * W + 12] {
        assert_eq!(mark[i], 255);
        assert_eq!(clear.candidate.pixel_bytes(i), sample);
        assert_eq!(clear.support[i], 255);
    }
    assert!(clear.recovered_donor_mark_pixels >= 10);
    for i in [8 * W + 13, 2 * W + 22, 5 * W + 11, ink] {
        assert_eq!(clear.candidate.pixel_bytes(i), target.pixel_bytes(i));
        assert_eq!(clear.support[i], 0);
    }
    let ambiguous = apply(true, &target, &paper, &target_guard);
    let middle = 6 * W + 13;
    assert_eq!(
        ambiguous.candidate.pixel_bytes(middle),
        target.pixel_bytes(middle)
    );
    assert_eq!(ambiguous.support[middle], 0);
}

#[test]
fn tiny_nonzero_native_alpha_admits_source_chroma() {
    let image = |rgb: [u16; 3], alpha: [u16; 4]| {
        let pixels = alpha
            .into_iter()
            .flat_map(|a| {
                [rgb[0], rgb[1], rgb[2], a]
                    .into_iter()
                    .flat_map(u16::to_le_bytes)
            })
            .collect();
        CanonicalImage::new(2, 2, BitDepth::Rgba16, pixels).unwrap()
    };
    let target = image([50001, 50002, 50003], [1, 0, 1, 1]);
    let donor = image([50300; 3], [1, 1, 0, 1]);
    let guide = image([65535, 44000, 33000], [1, 1, 1, 0]);
    let p = [[0., 0.], [1., 0.], [0., 1.]];
    let panels = [GuidePanel {
        bounds: [0, 0, 2, 2],
        target: p,
        donor: p,
        guide: p,
    }];
    let r = project_guide(GuideInputs {
        target: &target,
        donor: &donor,
        guide: &guide,
        art: &[255; 4],
        target_guard: &[0; 4],
        donor_guard: &[0; 4],
        panels: &panels,
    })
    .unwrap();
    assert_eq!(r.support, [255, 0, 0, 0]);
    assert_eq!(&r.candidate.bytes()[6..], &target.bytes()[6..]);
}
