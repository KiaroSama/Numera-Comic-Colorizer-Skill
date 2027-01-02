use colorizer_ir::PageClassification;
use image::{DynamicImage, GrayImage, Luma};

#[derive(Clone, Debug)]
pub struct ClassificationEvidence {
    pub visible_pixels: u64,
    pub colored_pixels: u64,
    pub monochrome_art_pixels: u64,
    pub color_pixel_ratio: f32,
    pub colored_mask: GrayImage,
}

pub fn classify_page_image(img: &DynamicImage) -> (PageClassification, ClassificationEvidence) {
    let mut colored_mask = GrayImage::new(img.width(), img.height());
    let mut visible = 0u64;
    let mut colored = 0u64;
    let mut neutral_art = 0u64;
    let mut color_tiles = [false; 16];
    let mut visible_tiles = [0u64; 16];
    let mut binary_dark = [0u64; 16];
    let mut binary_light = [0u64; 16];
    let width = img.width() as usize;
    let height = img.height() as usize;
    for (i, pixel) in img.to_rgba16().pixels().enumerate() {
        let [r, g, b, alpha] = pixel.0;
        if alpha == 0 {
            continue;
        }
        visible += 1;
        let tile = ((i / width) * 4 / height) * 4 + (i % width) * 4 / width;
        visible_tiles[tile] += 1;
        let high = r.max(g).max(b);
        let low = r.min(g).min(b);
        let spread = high - low;
        // Preserve low-chroma source samples without treating codec noise as a colored page.
        if spread >= 257 {
            colored_mask.as_mut()[i] = 255;
        }
        if spread >= 2570 && u32::from(spread) * 12 >= u32::from(high) {
            colored += 1;
            color_tiles[tile] = true;
        } else if high < 61_000 && high > 2_000 {
            neutral_art += 1;
        } else if alpha == u16::MAX && spread < 257 {
            if high <= 2_000 {
                binary_dark[tile] += 1;
            } else if high >= 61_000 {
                binary_light[tile] += 1;
            }
        }
    }
    // A black/white artwork tile has no midtones to count. Require a
    // substantial opaque population of both extremes and no detected
    // chromatic artwork in that tile. Blank gutters or sparse ink alone
    // are insufficient. These counts are disjoint from neutral_art above.
    for tile in 0..16 {
        let minimum = visible_tiles[tile].div_ceil(4);
        if !color_tiles[tile]
            && minimum != 0
            && binary_dark[tile] >= minimum
            && binary_light[tile] >= minimum
        {
            neutral_art += binary_dark[tile] + binary_light[tile];
        }
    }
    let ratio = if visible == 0 {
        0.
    } else {
        colored as f32 / visible as f32
    };
    let spread = color_tiles.into_iter().filter(|&v| v).count();
    let kind = if colored == 0 {
        PageClassification::Monochrome
    } else if ratio < 0.08 || (spread <= 2 && ratio < 0.18) {
        PageClassification::SpotColor
    } else if ratio < 0.65 && neutral_art * 5 >= visible {
        PageClassification::Mixed
    } else {
        PageClassification::Colored
    };
    (
        kind,
        ClassificationEvidence {
            visible_pixels: visible,
            colored_pixels: colored,
            monochrome_art_pixels: neutral_art,
            color_pixel_ratio: ratio,
            colored_mask,
        },
    )
}

pub(crate) fn mask_image(width: u32, height: u32, bytes: Vec<u8>) -> Option<GrayImage> {
    image::ImageBuffer::<Luma<u8>, Vec<u8>>::from_raw(width, height, bytes)
}
