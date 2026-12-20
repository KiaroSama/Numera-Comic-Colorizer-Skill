use colorcore_rs::{BitDepth, CanonicalImage};
use colorizer_ir::{ColorizerError, ColorizerResult, Page, journal::atomic_write_with};
use std::{io::Write, path::Path};

pub(super) fn write_rendered(
    img: &CanonicalImage,
    has_alpha: bool,
    path: &Path,
) -> ColorizerResult<()> {
    let (width, height) = img.dimensions();
    let depth = img.bit_depth();
    let rgba_stride = depth.bytes_per_pixel();
    let channels = if has_alpha { 4 } else { 3 };
    let rgba_row_len = width as usize * rgba_stride;
    atomic_write_with(path, |file| {
        {
            let mut encoder = png::Encoder::new(&mut *file, width, height);
            encoder.set_color(if has_alpha {
                png::ColorType::Rgba
            } else {
                png::ColorType::Rgb
            });
            encoder.set_depth(match depth {
                BitDepth::Rgba8 => png::BitDepth::Eight,
                BitDepth::Rgba16 => png::BitDepth::Sixteen,
            });
            encoder.set_compression(png::Compression::Fast);
            let mut writer = encoder.write_header().map_err(png_error)?;
            let mut stream = writer.stream_writer().map_err(png_error)?;
            let sample_size = rgba_stride / 4;
            let mut row = Vec::with_capacity(width as usize * channels * sample_size);
            for pixels in img.bytes().chunks_exact(rgba_row_len) {
                match depth {
                    BitDepth::Rgba8 if has_alpha => stream.write_all(pixels)?,
                    BitDepth::Rgba8 => {
                        row.clear();
                        for pixel in pixels.as_chunks::<4>().0 {
                            row.extend_from_slice(&pixel[..3]);
                        }
                        stream.write_all(&row)?;
                    }
                    BitDepth::Rgba16 => {
                        row.clear();
                        for pixel in pixels.as_chunks::<8>().0 {
                            for sample in pixel[..2 * channels].as_chunks::<2>().0 {
                                row.extend_from_slice(&[sample[1], sample[0]]);
                            }
                        }
                        stream.write_all(&row)?;
                    }
                }
            }
            stream.finish().map_err(png_error)?;
            writer.finish().map_err(png_error)?;
        }
        if file.metadata()?.len() > Page::MAX_PNG_BYTES {
            return Err(ColorizerError::BudgetExhausted("rendered PNG size".into()));
        }
        Ok(())
    })
}

fn png_error(error: png::EncodingError) -> ColorizerError {
    crate::files::invalid(format!("rendered PNG: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streamed_encoding_preserves_rgb_and_rgba_samples_at_both_depths() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("page.png");
        let samples = [
            0x0102u16, 0x89fe, 0xfd45, 0x0654, 0x0087, 0xbaab, 0x8aba, 0x4321,
        ];
        for (depth, data) in [
            (BitDepth::Rgba8, samples.map(|n| n as u8).to_vec()),
            (
                BitDepth::Rgba16,
                samples.into_iter().flat_map(u16::to_le_bytes).collect(),
            ),
        ] {
            let canonical = CanonicalImage::new(1, 2, depth, data.clone()).unwrap();
            for alpha in [true, false] {
                write_rendered(&canonical, alpha, &path).unwrap();
                let read = image::open(&path).unwrap();
                let stride = depth.bytes_per_pixel();
                let expected: Vec<_> = data
                    .chunks_exact(stride)
                    .flat_map(|pixel| &pixel[..if alpha { stride } else { stride * 3 / 4 }])
                    .copied()
                    .collect();
                assert_eq!(read.color().has_alpha(), alpha);
                assert_eq!(read.as_bytes(), expected);
            }
        }
    }
}
