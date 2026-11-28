use crate::field::neighbors;
use crate::*;

pub trait ComputeKernel {
    fn backend_name(&self) -> &str;
    fn compose_linear_buffer(
        &self,
        source: &[[f32; 4]],
        field: &[[f32; 4]],
        output: &mut [[f32; 4]],
    ) -> CoreResult<()>;
    fn permits_cpu_retry(&self) -> bool {
        false
    }
}
#[derive(Clone, Copy, Debug, Default)]
pub struct CpuComputeKernel;
impl ComputeKernel for CpuComputeKernel {
    fn backend_name(&self) -> &str {
        "cpu"
    }
    fn compose_linear_buffer(
        &self,
        source: &[[f32; 4]],
        field: &[[f32; 4]],
        output: &mut [[f32; 4]],
    ) -> CoreResult<()> {
        if source.len() != field.len() || source.len() != output.len() {
            return Err(CoreError::Invalid("compute buffer length"));
        }
        for ((s, f), out) in source.iter().zip(field).zip(output) {
            *out = std::array::from_fn(|i| {
                if i == 3 {
                    s[i]
                } else {
                    s[i] * (1.0 - f[3] * (1.0 - f[i]))
                }
            });
        }
        Ok(())
    }
}
pub fn compose_page(
    source: &CanonicalImage,
    masks: &MaskBuffers,
    layer: &ColorLayer,
    options: &ComposeOptions,
    backend: &dyn ComputeKernel,
) -> CoreResult<ComposedPage> {
    let n = masks.validate()?;
    if source.dimensions() != (masks.width, masks.height)
        || (layer.width, layer.height) != source.dimensions()
        || layer.alpha.len() != n
        || layer.field_linear_rgb.len() != n
        || layer.region_ids != masks.r
    {
        return Err(CoreError::Invalid("layer dimensions or region IDs"));
    }
    if !options.min_ink_visibility_contrast.is_finite()
        || options.min_ink_visibility_contrast < 1.0
        || !(0.0..=1.0).contains(&options.preserve_black_ink_threshold)
    {
        return Err(CoreError::Invalid("invalid ink options"));
    }
    let rgb: Vec<_> = (0..n)
        .map(|i| {
            let [r, g, b] = source.linear_rgb(i);
            [r, g, b, 1.0]
        })
        .collect();
    let mut field = Vec::with_capacity(n);
    for (i, &[r, g, b]) in layer.field_linear_rgb.iter().enumerate() {
        if layer.alpha[i] > masks.a[i] || [r, g, b].into_iter().any(|v| !(0.0..=1.0).contains(&v)) {
            return Err(CoreError::Invalid("layer alpha or color factor"));
        }
        let [sr, sg, sb, _] = rgb[i];
        let lum = relative_luminance([sr, sg, sb]);
        let mut a = f32::from(layer.alpha[i]) / 255.0;
        if lum <= options.preserve_black_ink_threshold {
            a = 0.0;
        }
        if a > 0.0 {
            let target = relative_luminance([sr * r, sg * g, sb * b]);
            let ink = neighbors(i, masks.width as usize, n)
                .into_iter()
                .flatten()
                .map(|j| {
                    let [r, g, b, _] = rgb[j];
                    relative_luminance([r, g, b])
                })
                .filter(|&v| v <= options.preserve_black_ink_threshold)
                .reduce(f32::max);
            if let Some(ink) = ink
                && target < lum
            {
                let floor =
                    ((ink + 0.05) * options.min_ink_visibility_contrast - 0.05).clamp(0.0, lum);
                a = a.min((lum - floor) / (lum - target));
            }
            if options.strict_luminance_diagnostic && lum - target > 0.04 {
                a = a.min(0.04 / (lum - target));
            }
        }
        field.push([r, g, b, a]);
    }
    let mut out = vec![[0.0; 4]; n];
    let mut backend_used = backend.backend_name().to_owned();
    match backend.compose_linear_buffer(&rgb, &field, &mut out) {
        Err(CoreError::DeviceLost(reason)) if backend.permits_cpu_retry() => {
            out.fill([0.0; 4]);
            CpuComputeKernel.compose_linear_buffer(&rgb, &field, &mut out)?;
            backend_used = format!("cpu (GPU device lost: {reason})");
        }
        result => result?,
    }
    let mut bytes = source.bytes().to_vec();
    let stride = source.bit_depth().bytes_per_pixel();
    let mut editable_colored_pixels = 0;
    for (i, p) in bytes.chunks_exact_mut(stride).enumerate() {
        if field[i][3] == 0.0 {
            continue;
        }
        for (c, &v) in out[i][..3].iter().enumerate() {
            if !v.is_finite() {
                return Err(CoreError::Invalid("nonfinite compute result"));
            }
            match source.bit_depth() {
                BitDepth::Rgba8 => p[c] = linear_to_srgb_u8(v),
                BitDepth::Rgba16 => p[2 * c..2 * c + 2].copy_from_slice(
                    &((linear_to_srgb_f32(v) * 65535.0).round() as u16).to_le_bytes(),
                ),
            }
        }
        editable_colored_pixels += u64::from(p != source.pixel_bytes(i));
    }
    for (i, p) in bytes.chunks_exact_mut(stride).enumerate() {
        if masks.protected(i) {
            p.copy_from_slice(source.pixel_bytes(i));
        }
    }
    let image = CanonicalImage::new(source.width(), source.height(), source.bit_depth(), bytes)?;
    let protected_changed_pixels = count_protected_pixel_diffs(source, &image, masks)?;
    Ok(ComposedPage {
        image,
        protected_changed_pixels,
        editable_colored_pixels,
        backend_used,
    })
}
