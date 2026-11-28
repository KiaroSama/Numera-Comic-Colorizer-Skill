use colorizer_ir::{ColorizerError, ColorizerResult};

pub type Rect = [u32; 4];

pub(crate) fn checked(rect: Rect, size: [u32; 2]) -> ColorizerResult<Rect> {
    let [x, y, w, h] = rect;
    if w == 0
        || h == 0
        || x.checked_add(w).is_none_or(|v| v > size[0])
        || y.checked_add(h).is_none_or(|v| v > size[1])
    {
        return Err(ColorizerError::Validation(
            "crop lies outside its image".into(),
        ));
    }
    Ok(rect)
}
pub(crate) fn union(a: Rect, b: Rect) -> Rect {
    let x = a[0].min(b[0]);
    let y = a[1].min(b[1]);
    [
        x,
        y,
        (a[0] + a[2]).max(b[0] + b[2]) - x,
        (a[1] + a[3]).max(b[1] + b[3]) - y,
    ]
}
pub(crate) fn overlaps(a: Rect, b: Rect) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}
pub(crate) fn pad(rect: Rect, radius: u32, size: [u32; 2]) -> Rect {
    let [x, y, w, h] = rect;
    let left = x.saturating_sub(radius);
    let top = y.saturating_sub(radius);
    [
        left,
        top,
        (x + w).saturating_add(radius).min(size[0]) - left,
        (y + h).saturating_add(radius).min(size[1]) - top,
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContextCrop {
    pub target: Rect,
    pub context: Rect,
}

pub fn plan_context_crops(
    size: [u32; 2],
    panels: &[Rect],
    focal_regions: &[Rect],
    context_padding: u32,
) -> ColorizerResult<Vec<ContextCrop>> {
    checked([0, 0, size[0], size[1]], size)?;
    for &rect in panels.iter().chain(focal_regions) {
        checked(rect, size)?;
    }
    let targets = if panels.is_empty() {
        vec![[0, 0, size[0], size[1]]]
    } else {
        panels.to_vec()
    };
    let mut output = Vec::new();
    for target in targets {
        let mut context = pad(target, context_padding, size);
        loop {
            let before = context;
            for &focal in focal_regions {
                if overlaps(context, focal) {
                    context = union(context, pad(focal, context_padding, size));
                }
            }
            if context == before {
                break;
            }
        }
        output.push(ContextCrop { target, context });
    }
    Ok(output)
}
