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
pub const COMPOSE_STRIP_BYTES_PER_PIXEL: usize = 3 * size_of::<[f32; 4]>();

#[derive(Clone, Copy, Debug)]
pub struct ComposeBudget {
    /// Limit for the three CPU strip buffers. Inputs, the final image, and backend allocations are separate.
    pub max_working_bytes: usize,
}

impl Default for ComposeBudget {
    fn default() -> Self {
        Self {
            max_working_bytes: 32 * 1024 * 1024,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct StripPlan {
    pub rows_per_strip: usize,
    pub working_bytes: usize,
    pub output_bytes: usize,
}

/// Plans complete rows; a budget too small for one row returns an error.
pub fn plan_compose_strips(
    width: u32,
    height: u32,
    bit_depth: BitDepth,
    max_working_bytes: usize,
) -> CoreResult<StripPlan> {
    let n = crate::types::pixel_count(width, height)?;
    let bytes_per_row = width as usize * COMPOSE_STRIP_BYTES_PER_PIXEL;
    let rows_per_strip = (max_working_bytes / bytes_per_row).min(height as usize);
    if rows_per_strip == 0 {
        return Err(CoreError::Invalid("composition budget cannot fit one row"));
    }
    Ok(StripPlan {
        rows_per_strip,
        working_bytes: rows_per_strip * bytes_per_row,
        output_bytes: n * bit_depth.bytes_per_pixel(),
    })
}

pub fn compose_page(
    source: &CanonicalImage,
    masks: &MaskBuffers,
    layer: &ColorLayer,
    options: &ComposeOptions,
    backend: &dyn ComputeKernel,
) -> CoreResult<ComposedPage> {
    compose_page_with_budget(
        source,
        masks,
        layer,
        options,
        backend,
        ComposeBudget::default(),
    )
}

pub fn compose_page_with_budget(
    source: &CanonicalImage,
    masks: &MaskBuffers,
    layer: &ColorLayer,
    options: &ComposeOptions,
    backend: &dyn ComputeKernel,
    budget: ComposeBudget,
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
    for (i, factor) in layer.field_linear_rgb.iter().enumerate() {
        if layer.alpha[i] > masks.a[i] || factor.iter().any(|v| !(0.0..=1.0).contains(v)) {
            return Err(CoreError::Invalid("layer alpha or color factor"));
        }
    }
    let depth = source.bit_depth();
    let plan = plan_compose_strips(masks.width, masks.height, depth, budget.max_working_bytes)?;
    let width = masks.width as usize;
    let strip_pixels = width * plan.rows_per_strip;
    let stride = depth.bytes_per_pixel();
    let mut bytes = source.bytes().to_vec();
    let mut rgb = vec![[0.0; 4]; strip_pixels];
    let mut field = vec![[0.0; 4]; strip_pixels];
    let mut out = vec![[0.0; 4]; strip_pixels];
    let mut render = |kernel: &dyn ComputeKernel| -> CoreResult<u64> {
        let mut changed = 0;
        for start in (0..n).step_by(strip_pixels) {
            let end = (start + strip_pixels).min(n);
            let count = end - start;
            let (rgb, field, out) = (&mut rgb[..count], &mut field[..count], &mut out[..count]);
            for (j, s) in rgb.iter_mut().enumerate() {
                let [r, g, b] = source.linear_rgb(start + j);
                *s = [r, g, b, 1.0];
            }
            for (j, factor) in field.iter_mut().enumerate() {
                let i = start + j;
                let [r, g, b] = layer.field_linear_rgb[i];
                let [sr, sg, sb, _] = rgb[j];
                let lum = relative_luminance([sr, sg, sb]);
                let mut a = f32::from(layer.alpha[i]) / 255.0;
                if lum <= options.preserve_black_ink_threshold {
                    a = 0.0;
                }
                if a > 0.0 {
                    let target = relative_luminance([sr * r, sg * g, sb * b]);
                    if target < lum {
                        let ink = neighbors(i, width, n)
                            .into_iter()
                            .flatten()
                            .filter(|&k| !source.alpha_is_zero(k))
                            .map(|k| {
                                // Read across strip boundaries without allocating halo rows.
                                let rgb = if (start..end).contains(&k) {
                                    let [r, g, b, _] = rgb[k - start];
                                    [r, g, b]
                                } else {
                                    source.linear_rgb(k)
                                };
                                relative_luminance(rgb)
                            })
                            .filter(|&v| v <= options.preserve_black_ink_threshold)
                            .reduce(f32::max);
                        if let Some(ink) = ink {
                            let floor = ((ink + 0.05) * options.min_ink_visibility_contrast - 0.05)
                                .clamp(0.0, lum);
                            a = a.min((lum - floor) / (lum - target));
                        }
                    }
                    if options.strict_luminance_diagnostic && lum - target > 0.04 {
                        a = a.min(0.04 / (lum - target));
                    }
                }
                *factor = [r, g, b, a];
            }
            out.fill([0.0; 4]);
            kernel.compose_linear_buffer(rgb, field, out)?;
            for (j, p) in bytes[start * stride..end * stride]
                .chunks_exact_mut(stride)
                .enumerate()
            {
                if field[j][3] == 0.0 {
                    continue;
                }
                for (c, &v) in out[j][..3].iter().enumerate() {
                    if !v.is_finite() {
                        return Err(CoreError::Invalid("nonfinite compute result"));
                    }
                    match depth {
                        BitDepth::Rgba8 => p[c] = linear_to_srgb_u8(v),
                        BitDepth::Rgba16 => p[2 * c..2 * c + 2].copy_from_slice(
                            &((linear_to_srgb_f32(v) * 65535.0).round() as u16).to_le_bytes(),
                        ),
                    }
                }
                changed += u64::from(p != source.pixel_bytes(start + j));
            }
        }
        Ok(changed)
    };
    let (editable_colored_pixels, backend_used, fallback_reason) = match render(backend) {
        Err(CoreError::DeviceLost(reason)) if backend.permits_cpu_retry() => {
            // Rewrite completed strips too so the page never mixes backend results.
            let reason = CoreError::DeviceLost(reason).to_string();
            (
                render(&CpuComputeKernel)?,
                format!("cpu ({reason})"),
                Some(reason),
            )
        }
        result => (result?, backend.backend_name().to_owned(), None),
    };
    let image = CanonicalImage::new(source.width(), source.height(), source.bit_depth(), bytes)?;
    let protected_changed_pixels = count_protected_pixel_diffs(source, &image, masks)?;
    Ok(ComposedPage {
        image,
        protected_changed_pixels,
        editable_colored_pixels,
        backend_used,
        fallback_reason,
    })
}
