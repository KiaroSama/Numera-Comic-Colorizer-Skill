use colorcore_rs::{BitDepth, CanonicalImage};
use colorizer_vision::{MaskBuffers, interior_points, refine_labels, spaced_interior_points};
use image::{DynamicImage, GrayImage, Luma};
use std::{collections::BTreeSet, num::NonZeroU32};

fn editable(w: u32, h: u32) -> MaskBuffers {
    let n = (w * h) as usize;
    MaskBuffers {
        width: w,
        height: h,
        p: vec![0; n],
        u: vec![0; n],
        e: vec![255; n],
        a: vec![255; n],
        r: vec![7; n],
    }
}
fn paper(w: u32, h: u32) -> DynamicImage {
    DynamicImage::ImageLuma8(GrayImage::from_pixel(w, h, Luma([240])))
}

#[test]
fn narrow_break_splits_flats_without_widening_ink_or_crossing_existing_regions() {
    let mut mask = editable(31, 15);
    let mut img = GrayImage::from_pixel(31, 15, Luma([240]));
    for y in 0..15 {
        if y != 7 {
            img.put_pixel(14, y, Luma([0]));
        }
        for x in 25..31 {
            mask.r[(y * 31 + x) as usize] = 99;
        }
    }
    for (i, class) in [(20, 1), (21, 2), (22, 0)] {
        mask.p[i] = if class == 1 { 255 } else { 0 };
        mask.u[i] = if class == 2 { 255 } else { 0 };
        mask.e[i] = 0;
        mask.a[i] = 0;
        mask.r[i] = 0;
    }
    let img = DynamicImage::ImageLuma8(img);
    let next = refine_labels(&img, &mask, 1, 32).unwrap();
    assert_eq!(next, refine_labels(&img, &mask, 1, 32).unwrap());
    assert_ne!(next[7 * 31 + 4], next[7 * 31 + 20]);
    assert_eq!(next[7 * 31 + 28], 99);
    assert_eq!(next.iter().copied().collect::<BTreeSet<_>>().len(), 4);
    for (i, &label) in next.iter().enumerate() {
        assert_eq!(label == 0, mask.protected(i));
    }
}

#[test]
fn large_label_counts_and_thin_or_dark_artwork_keep_all_editable_pixels() {
    let mask = editable(241, 5);
    let img = DynamicImage::ImageLuma8(GrayImage::from_fn(241, 5, |x, _| {
        Luma([if x % 6 == 0 { 0 } else { 255 }])
    }));
    let labels = refine_labels(&img, &mask, 1, 32).unwrap();
    assert_eq!(labels.iter().copied().collect::<BTreeSet<_>>().len(), 40);
    let all_ink = DynamicImage::ImageLuma8(GrayImage::new(241, 5));
    assert_eq!(refine_labels(&all_ink, &mask, 1, 32).unwrap(), mask.r);
    assert!(refine_labels(&paper(1, 1), &mask, 1, 32).is_err());
}

#[test]
fn maximum_clearance_hints_ignore_zero_coverage_and_break_ties_in_reading_order() {
    let mut mask = editable(8, 5);
    for (i, label) in mask.r.iter_mut().enumerate() {
        *label = if i % 8 < 5 { 7 } else { 42 };
    }
    mask.a[2 * 8 + 2] = 0;
    let paper = CanonicalImage::new(8, 5, BitDepth::Rgba8, vec![255; 8 * 5 * 4]).unwrap();
    let points = interior_points(&paper, &mask).unwrap();
    assert_eq!(points[&42].xy, [6, 1]);
    assert_eq!(points[&42].clearance, 2);
    assert_eq!(points[&7].xy, [1, 1]);
    assert_eq!(points[&7].active_pixels, 24);
    mask.r[0] = 0;
    assert!(interior_points(&paper, &mask).is_err());
}

#[test]
fn spaced_hints_keep_the_primary_and_exclude_ineligible_samples() {
    let (width, height) = (96, 48);
    let mut mask = editable(width, height);
    let mut pixels = vec![255; (width * height * 4) as usize];
    let region_pixel = |x, y| (y * width + x) as usize;
    for y in 0..height {
        let protected = region_pixel(20, y);
        mask.p[protected] = 255;
        mask.e[protected] = 0;
        mask.a[protected] = 0;
        mask.r[protected] = 0;
        mask.a[region_pixel(40, y)] = 0;
        let ink = region_pixel(60, y);
        pixels[ink * 4..ink * 4 + 3].fill(0);
    }
    let source = CanonicalImage::new(width, height, BitDepth::Rgba8, pixels).unwrap();
    let spacing = NonZeroU32::new(8).unwrap();
    let regions = spaced_interior_points(&source, &mask, spacing).unwrap();
    let hints = &regions[&7];
    assert_eq!(hints.primary, interior_points(&source, &mask).unwrap()[&7]);
    assert_eq!(hints.primary.active_pixels, u64::from((width - 3) * height));
    assert!(!hints.additional.is_empty());
    assert!(hints.additional.len() < 12);
    for (i, hint) in hints.additional.iter().enumerate() {
        let [x, y] = hint.xy;
        assert!(x < width && y < height);
        assert!(!matches!(x, 20 | 40 | 60));
        assert!(hint.clearance >= 2);
        for [other_x, other_y] in std::iter::once(hints.primary.xy)
            .chain(hints.additional[..i].iter().map(|point| point.xy))
        {
            assert!(x.abs_diff(other_x).max(y.abs_diff(other_y)) >= spacing.get());
        }
    }
    let out_of_reach = NonZeroU32::new(1000).unwrap();
    assert!(
        spaced_interior_points(&source, &mask, out_of_reach).unwrap()[&7]
            .additional
            .is_empty()
    );
}

#[test]
fn rejects_label_exhaustion_instead_of_wrapping_a_region_to_zero() {
    let mut mask = editable(513, 513);
    for i in 0..mask.e.len() {
        if (i % 513 + i / 513) % 2 != 0 {
            mask.e[i] = 0;
            mask.r[i] = 0;
            mask.a[i] = 0;
        }
    }
    assert!(refine_labels(&paper(513, 513), &mask, 1, 32).is_err());
}

#[test]
fn fine_screentone_dots_without_a_light_core_remain_one_flat() {
    let mask = editable(65, 65);
    let dots = DynamicImage::ImageLuma8(GrayImage::from_fn(65, 65, |x, y| {
        Luma([if x % 3 == 1 && y % 3 == 1 { 240 } else { 18 }])
    }));
    assert_eq!(refine_labels(&dots, &mask, 2, 32).unwrap(), mask.r);
}

#[test]
fn hints_avoid_ink_and_abstain_on_dark_flats_at_native_depth() {
    let mut masks = editable(10, 5);
    let mut pixels = Vec::new();
    for (i, label) in masks.r.iter_mut().enumerate() {
        let x = i % 10;
        let y = i / 10;
        *label = if x < 5 { 1 } else { 2 };
        let channel: u16 = if x >= 5 || (x == 2 && y == 2) {
            3000
        } else {
            60000
        };
        pixels.extend(
            [channel, channel, channel, u16::MAX]
                .into_iter()
                .flat_map(u16::to_le_bytes),
        );
    }
    let page = CanonicalImage::new(10, 5, BitDepth::Rgba16, pixels).unwrap();
    let points = interior_points(&page, &masks).unwrap();
    assert_eq!(points.len(), 1);
    assert_eq!(points[&1].xy, [1, 1]);
    assert_eq!(points[&1].active_pixels, 24);

    // Manual mask revisions can retain positive coverage at invisible source samples.
    let masks = editable(5, 5);
    let spacing = NonZeroU32::new(1).unwrap();
    for (depth, alpha_values) in [
        (BitDepth::Rgba8, &[0u16, 1, 255][..]),
        (BitDepth::Rgba16, &[0u16, 1, 256, u16::MAX][..]),
    ] {
        for &center_alpha in alpha_values {
            let mut pixels = Vec::new();
            for i in 0..25 {
                let alpha = if i == 12 { center_alpha } else { u16::MAX };
                match depth {
                    BitDepth::Rgba8 => pixels.extend([255, 255, 255, alpha.min(255) as u8]),
                    BitDepth::Rgba16 => pixels.extend(
                        [u16::MAX, u16::MAX, u16::MAX, alpha]
                            .into_iter()
                            .flat_map(u16::to_le_bytes),
                    ),
                }
            }
            let page = CanonicalImage::new(5, 5, depth, pixels).unwrap();
            let points = interior_points(&page, &masks).unwrap();
            let spaced = spaced_interior_points(&page, &masks, spacing).unwrap();
            let point = points[&7];
            let region = &spaced[&7];
            assert_eq!(region.primary, point);
            if center_alpha == 0 {
                assert_eq!(point.xy, [1, 1]);
                assert_eq!(point.clearance, 2);
                assert_eq!(point.active_pixels, 24);
                assert!(region.additional.iter().all(|p| p.xy != [2, 2]));
            } else {
                assert_eq!(point.xy, [2, 2]);
                assert_eq!(point.clearance, 3);
                assert_eq!(point.active_pixels, 25);
            }
        }

        let mut pixels = vec![255; 25 * depth.bytes_per_pixel()];
        for pixel in pixels.chunks_exact_mut(depth.bytes_per_pixel()) {
            match depth {
                BitDepth::Rgba8 => pixel[3] = 0,
                BitDepth::Rgba16 => pixel[6..8].fill(0),
            }
        }
        let page = CanonicalImage::new(5, 5, depth, pixels).unwrap();
        assert!(interior_points(&page, &masks).unwrap().is_empty());
        assert!(
            spaced_interior_points(&page, &masks, spacing)
                .unwrap()
                .is_empty()
        );
    }
}
