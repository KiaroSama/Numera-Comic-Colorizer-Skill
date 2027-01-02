use std::sync::LazyLock;

static SRGB_U8_TO_LINEAR: LazyLock<[f32; 256]> =
    LazyLock::new(|| std::array::from_fn(|x| srgb_to_linear(f32::from(x as u8) / 255.0)));

// Exact f32 transition thresholds for `(linear_to_srgb_f32(x) * 255.0).round() as u8`.
// Because `linear_to_srgb_f32` is monotonic on `[0.0, 1.0]`, binary searching IEEE-754
// bit patterns once yields bit-exact thresholds matching the scalar formula everywhere.
static LINEAR_TO_SRGB_U8_THRESHOLDS: LazyLock<[f32; 255]> = LazyLock::new(|| {
    let max_bits = 1.0f32.to_bits();
    let mut lo = 0.0f32.to_bits();
    std::array::from_fn(|i| {
        let target = i as u8 + 1;
        let mut a = lo;
        let mut b = max_bits;
        while a < b {
            let mid = a + (b - a) / 2;
            let v = (linear_to_srgb_f32(f32::from_bits(mid)) * 255.0).round() as u8;
            if v >= target {
                b = mid;
            } else {
                a = mid + 1;
            }
        }
        lo = a;
        f32::from_bits(a)
    })
});

pub fn srgb_to_linear(x: f32) -> f32 {
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}
pub fn srgb_u8_to_linear(x: u8) -> f32 {
    SRGB_U8_TO_LINEAR[usize::from(x)]
}
pub fn linear_to_srgb_f32(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if x <= 0.0031308 {
        12.92 * x
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    }
}
pub fn linear_to_srgb_u8(x: f32) -> u8 {
    if x.is_nan() || x <= 0.0 {
        return 0;
    }
    if x >= 1.0 {
        return 255;
    }
    LINEAR_TO_SRGB_U8_THRESHOLDS.partition_point(|&t| x >= t) as u8
}
pub fn relative_luminance([r, g, b]: [f32; 3]) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}
pub fn linear_srgb_to_oklab([r, g, b]: [f32; 3]) -> [f32; 3] {
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}
pub fn oklab_to_linear_srgb([l, a, b]: [f32; 3]) -> [f32; 3] {
    let x = (l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let y = (l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let z = (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    [
        4.076_741_7 * x - 3.307_711_6 * y + 0.230_969_94 * z,
        -1.268_438 * x + 2.609_757_4 * y - 0.341_319_38 * z,
        -0.004_196_086_3 * x - 0.703_418_6 * y + 1.707_614_7 * z,
    ]
}
pub fn oklab_delta_e(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.into_iter()
        .zip(b)
        .map(|(x, y)| (x - y).powi(2))
        .sum::<f32>()
        .sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srgb_luts_match_scalar_formulas_bit_for_bit() {
        for x in 0..=255u8 {
            assert_eq!(
                srgb_u8_to_linear(x).to_bits(),
                srgb_to_linear(f32::from(x) / 255.0).to_bits()
            );
        }
        let scalar = |x: f32| (linear_to_srgb_f32(x) * 255.0).round() as u8;
        assert_eq!(linear_to_srgb_u8(f32::NAN), scalar(f32::NAN));
        assert_eq!(linear_to_srgb_u8(-1.0), 0);
        assert_eq!(linear_to_srgb_u8(0.0), 0);
        assert_eq!(linear_to_srgb_u8(1.0), 255);
        assert_eq!(linear_to_srgb_u8(2.0), 255);
        for &t in LINEAR_TO_SRGB_U8_THRESHOLDS.iter() {
            for probe in [t.next_down(), t, t.next_up()] {
                assert_eq!(linear_to_srgb_u8(probe), scalar(probe), "probe={probe:e}");
            }
        }
        for i in 0..=10_000u32 {
            let x = i as f32 / 10_000.0;
            assert_eq!(linear_to_srgb_u8(x), scalar(x), "x={x}");
        }
    }
}
