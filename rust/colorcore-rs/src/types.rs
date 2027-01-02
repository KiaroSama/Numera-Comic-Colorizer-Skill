use crate::{CoreError, CoreResult, srgb_to_linear, srgb_u8_to_linear};
use std::collections::BTreeMap;
pub(crate) fn pixel_count(w: u32, h: u32) -> CoreResult<usize> {
    let n = u64::from(w) * u64::from(h);
    if n == 0 || n > 64 * 1024 * 1024 {
        return Err(CoreError::Invalid("unsupported image size"));
    }
    Ok(n as usize)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BitDepth {
    Rgba8,
    Rgba16,
}
impl BitDepth {
    pub const fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Rgba8 => 4,
            Self::Rgba16 => 8,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanonicalImage {
    width: u32,
    height: u32,
    depth: BitDepth,
    bytes: Vec<u8>,
}
impl CanonicalImage {
    /// RGBA16 samples use little-endian order.
    pub fn new(width: u32, height: u32, depth: BitDepth, bytes: Vec<u8>) -> CoreResult<Self> {
        if bytes.len() != pixel_count(width, height)? * depth.bytes_per_pixel() {
            return Err(CoreError::Invalid("canonical buffer length"));
        }
        Ok(Self {
            width,
            height,
            depth,
            bytes,
        })
    }
    pub const fn width(&self) -> u32 {
        self.width
    }
    pub const fn height(&self) -> u32 {
        self.height
    }
    pub const fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }
    pub const fn bit_depth(&self) -> BitDepth {
        self.depth
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub fn pixel_bytes(&self, i: usize) -> &[u8] {
        let s = self.depth.bytes_per_pixel();
        &self.bytes[i * s..][..s]
    }
    /// Transparent means an exactly zero native alpha sample, not rounded opacity.
    pub fn alpha_is_zero(&self, i: usize) -> bool {
        let p = self.pixel_bytes(i);
        match self.depth {
            BitDepth::Rgba8 => p[3] == 0,
            BitDepth::Rgba16 => p[6] == 0 && p[7] == 0,
        }
    }
    pub fn linear_rgb(&self, i: usize) -> [f32; 3] {
        let p = self.pixel_bytes(i);
        match self.depth {
            BitDepth::Rgba8 => [
                srgb_u8_to_linear(p[0]),
                srgb_u8_to_linear(p[1]),
                srgb_u8_to_linear(p[2]),
            ],
            BitDepth::Rgba16 => std::array::from_fn(|c| {
                srgb_to_linear(f32::from(u16::from_le_bytes([p[2 * c], p[2 * c + 1]])) / 65535.0)
            }),
        }
    }
}
#[derive(Clone, Debug)]
pub struct MaskBuffers {
    pub width: u32,
    pub height: u32,
    pub p: Vec<u8>,
    pub e: Vec<u8>,
    pub u: Vec<u8>,
    pub a: Vec<u8>,
    pub r: Vec<u16>,
}
impl MaskBuffers {
    pub fn protected(&self, i: usize) -> bool {
        self.p[i] != 0 || self.u[i] != 0 || self.e[i] == 0
    }
    pub fn validate(&self) -> CoreResult<usize> {
        let n = pixel_count(self.width, self.height)?;
        if [
            self.p.len(),
            self.e.len(),
            self.u.len(),
            self.a.len(),
            self.r.len(),
        ]
        .into_iter()
        .any(|x| x != n)
        {
            return Err(CoreError::Invalid("mask buffer length"));
        }
        for i in 0..n {
            if [self.p[i], self.e[i], self.u[i]]
                .into_iter()
                .filter(|&v| v != 0)
                .count()
                > 1
            {
                return Err(CoreError::Invalid("overlapping mask classes"));
            }
            if self.protected(i) && self.a[i] != 0 {
                return Err(CoreError::Invalid("coverage on protected pixel"));
            }
        }
        Ok(n)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorMode {
    RegionFlat,
    SmoothField,
}
#[derive(Clone, Copy, Debug)]
pub struct RegionColor {
    pub srgb: [u8; 3],
    pub linear_factor: [f32; 3],
    pub scene_tint_multiplier: Option<[f32; 3]>,
}
impl RegionColor {
    pub fn from_srgb(srgb: [u8; 3]) -> Self {
        Self {
            srgb,
            linear_factor: srgb.map(crate::srgb_u8_to_linear),
            scene_tint_multiplier: None,
        }
    }
    pub fn with_scene_lighting(
        mut self,
        tint_srgb: Option<[u8; 3]>,
        temperature_bias: f32,
        saturation_multiplier: f32,
    ) -> Self {
        let tint = tint_srgb.map_or([1.0; 3], |rgb| rgb.map(crate::srgb_u8_to_linear));
        let temperature = [
            1.0 + 0.15 * temperature_bias,
            1.0,
            1.0 - 0.15 * temperature_bias,
        ];
        let lit =
            std::array::from_fn(|i| (self.linear_factor[i] * tint[i] * temperature[i]).min(1.0));
        let luminance = crate::relative_luminance(lit);
        self.linear_factor =
            lit.map(|v| (luminance + (v - luminance) * saturation_multiplier).clamp(0.0, 1.0));
        self
    }
    pub fn factor(self) -> CoreResult<[f32; 3]> {
        let tint = self.scene_tint_multiplier.unwrap_or([1.0; 3]);
        if self
            .linear_factor
            .into_iter()
            .any(|x| !(0.0..=1.0).contains(&x))
            || tint.into_iter().any(|x| !x.is_finite() || x < 0.0)
        {
            return Err(CoreError::Invalid("color factor or tint"));
        }
        Ok(std::array::from_fn(|i| {
            (self.linear_factor[i] * tint[i]).min(1.0)
        }))
    }
}
#[derive(Clone, Debug, Default)]
pub struct RegionColorPlan {
    pub regions: BTreeMap<u16, RegionColor>,
}
#[derive(Clone, Debug)]
pub struct ColorLayer {
    pub width: u32,
    pub height: u32,
    pub mode: ColorMode,
    pub algorithm_version: String,
    pub field_linear_rgb: Vec<[f32; 3]>,
    pub alpha: Vec<u8>,
    pub region_ids: Vec<u16>,
}
#[derive(Clone, Copy, Debug)]
pub struct ComposeOptions {
    pub strict_luminance_diagnostic: bool,
    pub min_ink_visibility_contrast: f32,
    pub preserve_black_ink_threshold: f32,
}
impl Default for ComposeOptions {
    fn default() -> Self {
        Self {
            strict_luminance_diagnostic: false,
            min_ink_visibility_contrast: 1.15,
            preserve_black_ink_threshold: 0.01,
        }
    }
}
#[derive(Debug)]
pub struct ComposedPage {
    pub image: CanonicalImage,
    pub protected_changed_pixels: u64,
    pub editable_colored_pixels: u64,
    pub backend_used: String,
    pub fallback_reason: Option<String>,
}
