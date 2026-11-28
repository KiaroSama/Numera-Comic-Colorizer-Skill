use colorcore_rs::{CoreError, CoreResult};
#[derive(Clone, Copy, Debug)]
pub struct MemoryBudget {
    pub bytes: u64,
}
impl Default for MemoryBudget {
    fn default() -> Self {
        Self { bytes: 536_870_912 }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct TilePlan {
    pub width: u32,
    pub height: u32,
    pub tile_bytes: u64,
}
pub fn compute_tile_plan(
    width: u32,
    height: u32,
    bytes_per_pixel: u64,
    budget: MemoryBudget,
) -> CoreResult<TilePlan> {
    let total = u64::from(width) * u64::from(height);
    if total == 0
        || total > 64 * 1024 * 1024
        || bytes_per_pixel == 0
        || total.checked_mul(bytes_per_pixel).is_none()
        || bytes_per_pixel > budget.bytes
    {
        return Err(CoreError::Invalid(
            "unsupported tile dimensions or memory budget",
        ));
    }
    let capacity = (budget.bytes / bytes_per_pixel).min(total);
    let w = u64::from(width).min(capacity);
    let h = u64::from(height).min(capacity / w);
    Ok(TilePlan {
        width: w as u32,
        height: h as u32,
        tile_bytes: w * h * bytes_per_pixel,
    })
}
