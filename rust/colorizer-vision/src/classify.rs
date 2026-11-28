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
    for (i, pixel) in img.to_rgba16().pixels().enumerate() {
        let [r, g, b, alpha] = pixel.0;
        if alpha == 0 {
            continue;
        }
        visible += 1;
        let high = r.max(g).max(b);
        let low = r.min(g).min(b);
        let spread = high - low;
        // Preserve low-chroma source samples without treating codec noise as a colored page.
        if spread >= 257 {
            colored_mask.as_mut()[i] = 255;
        }
        if spread >= 2570 && u32::from(spread) * 12 >= u32::from(high) {
            colored += 1;
            let w = img.width() as usize;
            let x = (i % w) * 4 / w;
            let y = (i / w) * 4 / img.height() as usize;
            color_tiles[y * 4 + x] = true;
        } else if high < 61_000 && high > 2_000 {
            neutral_art += 1;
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
