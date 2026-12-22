use crate::*;

#[derive(Clone, Copy, Debug)]
pub enum DeclaredTransform {
    Identity,
    UniformScalePad {
        src_w: u32,
        src_h: u32,
        dst_w: u32,
        dst_h: u32,
        pad_left: u32,
        pad_top: u32,
        scale_x: f64,
        scale_y: f64,
    },
}

pub fn validate_and_register_candidate(
    dims: (u32, u32),
    candidate: &CanonicalImage,
    transform: DeclaredTransform,
) -> CoreResult<CanonicalImage> {
    let DeclaredTransform::UniformScalePad {
        src_w,
        src_h,
        dst_w,
        dst_h,
        pad_left,
        pad_top,
        scale_x,
        scale_y,
    } = transform
    else {
        return if candidate.dimensions() == dims {
            Ok(candidate.clone())
        } else {
            Err(CoreError::Invalid(
                "candidate dimensions require a declared transform",
            ))
        };
    };
    let n = crate::types::pixel_count(src_w, src_h)?;
    let w = f64::from(src_w) * scale_x;
    let h = f64::from(src_h) * scale_y;
    if dims != (src_w, src_h)
        || candidate.dimensions() != (dst_w, dst_h)
        || !scale_x.is_finite()
        || !scale_y.is_finite()
        || w + 0.001 < 1.0
        || h + 0.001 < 1.0
        || scale_x.max(scale_y) / scale_x.min(scale_y) > 1.01
        || w + f64::from(pad_left) > f64::from(dst_w) + 0.001
        || h + f64::from(pad_top) > f64::from(dst_h) + 0.001
    {
        return Err(CoreError::Invalid(
            "invalid or nonuniform candidate transform",
        ));
    }
    let mut bytes = Vec::with_capacity(n * candidate.bit_depth().bytes_per_pixel());
    for y in 0..src_h {
        for x in 0..src_w {
            let cx = (pad_left + ((f64::from(x) + 0.5) * scale_x).floor() as u32).min(dst_w - 1);
            let cy = (pad_top + ((f64::from(y) + 0.5) * scale_y).floor() as u32).min(dst_h - 1);
            bytes.extend_from_slice(
                candidate.pixel_bytes(cy as usize * dst_w as usize + cx as usize),
            );
        }
    }
    CanonicalImage::new(src_w, src_h, candidate.bit_depth(), bytes)
}
