//! Preserve the light and dark pattern of approved materials on resampled screens.
use colorcore_rs::{CanonicalImage, ColorLayer, CoreResult, RegionColorPlan, relative_luminance};

type Rgb = [f32; 3];

fn weighted(input: Rgb, factor: Rgb) -> f32 {
    relative_luminance(std::array::from_fn(|c| input[c] * factor[c]))
}

fn tint(input: Rgb, base: Rgb, host: Rgb) -> Rgb {
    let luminance = weighted(input, base);
    if luminance <= f32::EPSILON || host == base {
        return base;
    }
    // Remove the brightness component of the proposed correction. Weight it by
    // actual source RGB, since the compositor multiplies rather than replaces it.
    let delta = std::array::from_fn(|c| host[c] - base[c]);
    let brightness = weighted(input, delta) / luminance;
    let direction: Rgb = std::array::from_fn(|c| delta[c] - brightness * base[c]);
    // Scale the whole vector to the first channel boundary. Independent clipping
    // would reintroduce luminance drift. Keep host modulation local to the swatch.
    let mut mix = 1.0_f32;
    for (&b, d) in base.iter().zip(direction) {
        if d != 0.0 {
            let room = if d > 0.0 { 1.0 - b } else { b };
            mix = mix.min(room.min(0.12 * b) / d.abs());
        }
    }
    std::array::from_fn(|c| (base[c] + direction[c] * mix).clamp(0.0, 1.0))
}

pub(crate) fn retain_tone(
    source: &CanonicalImage,
    layer: &mut ColorLayer,
    plan: &RegionColorPlan,
) -> CoreResult<()> {
    for (i, value) in layer.field_linear_rgb.iter_mut().enumerate() {
        if layer.alpha[i] != 0
            && let Some(material) = plan.regions.get(&layer.region_ids[i])
        {
            *value = tint(source.linear_rgb(i), material.factor()?, *value);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_weighted_tone_without_discarding_host_chroma() {
        let base = [0.4, 0.7, 0.9];
        for source in [[1.0; 3], [0.15, 0.85, 0.36], [0.003; 3]] {
            let warm = tint(source, base, [0.9, 0.6, 0.3]);
            let cool = tint(source, base, [0.1, 0.2, 0.9]);
            assert!(warm[0] > base[0] && cool[0] < base[0]);
            for result in [warm, cool] {
                assert!((weighted(source, result) - weighted(source, base)).abs() < 1e-6);
                assert!(result.iter().all(|x| (0.0..=1.0).contains(x)));
            }
        }
        assert_eq!(tint([0.0; 3], base, [1.0; 3]), base);
        assert_eq!(tint([1.0; 3], base, base), base);
        assert_eq!(tint([1.0; 3], [1.0; 3], [0.1, 1.0, 0.5]), [1.0; 3]);
    }
}
