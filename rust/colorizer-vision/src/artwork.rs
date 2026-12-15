use colorcore_rs::MaskBuffers;
use colorizer_ir::{
    ArtworkCoverage, ArtworkReview, ColorizerError, ColorizerResult, MaskSet, Page, PageId,
    Sha256Digest, WorkRoot,
};
use image::{DynamicImage, ImageFormat};
use std::{collections::VecDeque, io::Cursor};

const EDGE_PAPER: u8 = 2;

#[derive(Clone, Copy, Debug)]
pub struct ReviewedArtworkInput<'a> {
    pub review: &'a ArtworkReview,
    pub png: &'a [u8],
}

fn invalid(message: impl Into<String>) -> ColorizerError {
    ColorizerError::Validation(message.into())
}

pub fn decode_gray_plane(
    name: &str,
    bytes: &[u8],
    width: u32,
    height: u32,
) -> ColorizerResult<Vec<u8>> {
    crate::still::inspect_still(bytes, ImageFormat::Png)?;
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(width);
    limits.max_image_height = Some(height);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let img = reader
        .decode()
        .map_err(|e| invalid(format!("mask override plane {name} PNG: {e}")))?;
    if (img.width(), img.height()) != (width, height) {
        return Err(invalid(format!(
            "mask override plane {name} PNG dimensions must be {width}x{height}"
        )));
    }
    // The PNG decoder expands sub-byte samples. Check the original IHDR, too.
    if img.color() != image::ColorType::L8 || bytes.get(24..26) != Some(&[8, 0]) {
        return Err(invalid(format!(
            "mask override plane {name} PNG must be 8-bit grayscale"
        )));
    }
    Ok(img.into_luma8().into_raw())
}

/// Read a guide's binary guard, art or support mask without expanding sub-byte inputs.
pub fn decode_guide_mask(bytes: &[u8], size: (u32, u32)) -> ColorizerResult<image::GrayImage> {
    let values = decode_gray_plane("guide", bytes, size.0, size.1)?;
    if values.iter().any(|&v| !matches!(v, 0 | 255)) {
        return Err(invalid("projected guide mask must be binary"));
    }
    image::GrayImage::from_raw(size.0, size.1, values)
        .ok_or_else(|| invalid("invalid guide mask dimensions"))
}

/// Four-connected, exactly white opaque source pixels reachable from the physical page edge.
/// Enclosed white artwork, off-white stock, screened tones and alpha never qualify as paper.
fn exterior_paper(img: DynamicImage) -> Vec<u8> {
    let (width, height) = (img.width() as usize, img.height() as usize);
    let mut white: Vec<u8> =
        if img.color().bits_per_pixel() / u16::from(img.color().channel_count()) > 8 {
            img.into_rgba16()
                .pixels()
                .map(|p| u8::from(p.0 == [u16::MAX; 4]))
                .collect()
        } else {
            img.into_rgba8()
                .pixels()
                .map(|p| u8::from(p.0 == [255; 4]))
                .collect()
        };
    let mut queue = VecDeque::new();
    let enqueue = |index: usize, white: &mut [u8], queue: &mut VecDeque<usize>| {
        if white[index] == 1 {
            white[index] = EDGE_PAPER;
            queue.push_back(index);
        }
    };
    for x in 0..width {
        enqueue(x, &mut white, &mut queue);
        enqueue((height - 1) * width + x, &mut white, &mut queue);
    }
    for y in 0..height {
        enqueue(y * width, &mut white, &mut queue);
        enqueue(y * width + width - 1, &mut white, &mut queue);
    }
    while let Some(i) = queue.pop_front() {
        let x = i % width;
        if x > 0 {
            enqueue(i - 1, &mut white, &mut queue);
        }
        if x + 1 < width {
            enqueue(i + 1, &mut white, &mut queue);
        }
        if i >= width {
            enqueue(i - width, &mut white, &mut queue);
        }
        if i + width < width * height {
            enqueue(i + width, &mut white, &mut queue);
        }
    }
    white
}

pub(crate) fn measure(
    input: ReviewedArtworkInput<'_>,
    page: &Page,
    prior: &MaskSet,
    masks: &MaskBuffers,
    root: &WorkRoot,
) -> ColorizerResult<ArtworkCoverage> {
    let review = input.review;
    if review.page_id != page.page_id
        || review.source_sha256 != page.canonical_sha256
        || review.prior_mask_sha256 != prior.mask_sha256
    {
        return Err(invalid(
            "reviewed artwork belongs to a different source or mask revision",
        ));
    }
    PageId::new(&review.reviewer)?;
    if review.reason.trim().is_empty() || review.reason.len() > 4096 {
        return Err(invalid(
            "reviewed artwork needs a reason of 1 to 4096 bytes",
        ));
    }
    if input.png.len() > 32 * 1024 * 1024
        || Sha256Digest::from_bytes(input.png) != review.mask_sha256
    {
        return Err(ColorizerError::DigestMismatch(
            "reviewed artwork PNG".into(),
        ));
    }
    let subjects = decode_gray_plane("reviewed artwork", input.png, page.width, page.height)?;
    let source = crate::still::verified_png(
        &root.resolve(&page.canonical_relpath)?,
        (page.width, page.height),
        &page.canonical_sha256,
        Page::MAX_INPUT_BYTES,
    )?;
    let exterior = exterior_paper(source);
    let mut coverage = ArtworkCoverage {
        review: review.clone(),
        carried_from_mask_sha256: None,
        subject_pixels: 0,
        considered_pixels: 0,
        active_editable_pixels: 0,
    };
    for (i, &subject) in subjects.iter().enumerate() {
        if !matches!(subject, 0 | 255) || (subject == 0 && masks.e[i] != 0) {
            return Err(invalid(
                "reviewed artwork must be binary and contain every editable pixel",
            ));
        }
        coverage.subject_pixels += u64::from(subject != 0);
        coverage.considered_pixels += u64::from(subject != 0 || exterior[i] != EDGE_PAPER);
        coverage.active_editable_pixels +=
            u64::from(masks.e[i] != 0 && masks.a[i] != 0 && exterior[i] != EDGE_PAPER);
    }
    if coverage.subject_pixels == 0 || coverage.considered_pixels == subjects.len() as u64 {
        return Err(invalid(
            "reviewed artwork must contain subjects and separate exterior white paper",
        ));
    }
    Ok(coverage)
}

pub(crate) fn inherit(
    page: &Page,
    current: &MaskSet,
    prior: &MaskBuffers,
    next: &MaskBuffers,
    root: &WorkRoot,
) -> ColorizerResult<Option<(ArtworkCoverage, Vec<u8>)>> {
    if prior.p != next.p || prior.e != next.e || prior.u != next.u || prior.a != next.a {
        return Err(invalid(
            "label-only revision changed protection, uncertainty or editable alpha",
        ));
    }
    if Sha256Digest::from_bounded_file(
        root.resolve(&page.canonical_relpath)?,
        Page::MAX_INPUT_BYTES,
    )? != page.canonical_sha256
    {
        return Err(ColorizerError::DigestMismatch(
            "label-only revision source".into(),
        ));
    }
    let Some(review) = &current.reviewed_artwork else {
        return Ok(None);
    };
    let path = current.artwork_path()?;
    let bytes = crate::masks::read_optional(root, &path, 32 * 1024 * 1024)?
        .ok_or_else(|| ColorizerError::MissingArtifact(path.to_string()))?;
    if Sha256Digest::from_bytes(&bytes) != review.review.mask_sha256 {
        return Err(ColorizerError::DigestMismatch(
            "inherited reviewed artwork PNG".into(),
        ));
    }
    let mut receipt = review.clone();
    receipt.carried_from_mask_sha256 = Some(current.mask_sha256.clone());
    Ok(Some((receipt, bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};

    #[test]
    fn paper_requires_a_four_way_path_of_opaque_white_native_samples() {
        let mut img = ImageBuffer::from_pixel(5, 5, Rgba([65535u16; 4]));
        for (x, y) in [(1, 2), (2, 1), (3, 2), (2, 3)] {
            img.put_pixel(x, y, Rgba([65534, 65534, 65534, 65535]));
        }
        img.put_pixel(4, 4, Rgba([65535, 65535, 65535, 65534]));
        let blank = exterior_paper(DynamicImage::ImageRgba16(img));
        assert_eq!(blank[0], 2);
        assert_ne!(blank[12], 2);
        assert_ne!(blank[24], 2);
        assert_ne!(blank[7], 2);
    }
}
