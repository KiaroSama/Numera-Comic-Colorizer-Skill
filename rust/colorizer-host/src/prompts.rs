use crate::RouteSelection;
use colorizer_ir::{ColorizerError, ColorizerResult, RegionId, RenderJobRequest, Sha256Digest};
use serde::{Deserialize, Serialize};
pub const FORBIDDEN_CHANGES: &[&str] = &[
    "Speech and thought bubbles",
    "Tails",
    "Outlines",
    "Text",
    "Captions",
    "SFX",
    "Numbers",
    "Signatures",
    "Watermarks",
    "Panel borders",
    "Redrawing or moving the composition",
    "Changing image dimensions or aspect ratio",
    "Altering source textures, screentones, hatching, or object shapes",
];
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptPack {
    pub route: RouteSelection,
    pub prompt: String,
    pub forbidden_changes: Vec<String>,
}
pub fn build_prompt_pack(
    job: &RenderJobRequest,
    route: RouteSelection,
) -> ColorizerResult<PromptPack> {
    prompt(job, route, None)
}
pub fn build_repair_prompt(
    job: &RenderJobRequest,
    route: RouteSelection,
    region: &RegionId,
    evidence: &Sha256Digest,
) -> ColorizerResult<PromptPack> {
    if !matches!(
        route,
        RouteSelection::SourceEditNativeMask | RouteSelection::SourceConditionedLocalMask
    ) || !job.region_mappings.iter().any(|m| &m.region_id == region)
    {
        return Err(ColorizerError::Validation(
            "repair requires a source edit and a bound region".into(),
        ));
    }
    prompt(job, route, Some((region, evidence)))
}
fn prompt(
    job: &RenderJobRequest,
    route: RouteSelection,
    repair: Option<(&RegionId, &Sha256Digest)>,
) -> ColorizerResult<PromptPack> {
    use RouteSelection::*;
    let mut text = match route {
        SourceEditNativeMask => "Use the verified source crop and native mask supplied by the host. Return an original color proposal at the declared geometry.",
        SourceConditionedLocalMask => "Use the verified source crop. Return an original color proposal at the declared geometry. The local compositor applies the mask.",
        PaletteOnlyFallback => "Return an original palette and material sheet only. No source image is supplied. Do not reproduce a comic page.",
        AwaitingHostRender => "Wait for a capable host or a manually prepared local original. Do not submit an external job.",
    }.to_owned();
    if let Some((region, evidence)) = repair {
        text.push_str(&format!(
            " Repair only region {region}; change no other region. Evidence SHA-256: {evidence}."
        ));
    }
    let data = serde_json::json!({"mode":job.mode,"references":job.references.iter().map(|r| &r.ref_id).collect::<Vec<_>>(),"colors":job.region_mappings.iter().filter(|m| repair.is_none_or(|(r,_)| r == &m.region_id)).collect::<Vec<_>>()});
    text.push_str(&format!(" Use the supplied reference bindings and color data: {data}. When a source crop is supplied: Preserve exact source dimensions, aspect ratio, geometry, ink, textures, screentones, and object shapes; apply color only."));
    if job.region_mappings.iter().any(|mapping| {
        mapping.selected_material_ref_id.is_some()
            && repair.is_none_or(|(region, _)| region == &mapping.region_id)
    }) {
        text.push_str(" For each region with selected_material_ref_id, use that reference association as its primary material. The other materials are supporting samples.");
    }
    if job.region_mappings.iter().any(|m| !m.materials.is_empty()) {
        text.push_str(" Each material entry names the patch for the assigned character, state and part. Match the approved base color. Use chroma_range for smooth color variation. luma_range and mean_luma_step describe contrast and grain in the reference.");
        if matches!(route, SourceEditNativeMask | SourceConditionedLocalMask) {
            text.push_str(" Select pixels equal to target.label in the verified 16-bit labels PNG in source coordinates. The bounds and interior pixel locate the assigned region. Apply the declared transform to the selection together with the source. Keep source tone, geometry, ink and protected samples. Do not transfer high-frequency patterns from the patch.");
        }
    } else if job.region_mappings.iter().any(|m| m.target.is_some())
        && matches!(route, SourceEditNativeMask | SourceConditionedLocalMask)
    {
        text.push_str(" Select pixels equal to target.label in the verified 16-bit labels PNG in source coordinates. The bounds and interior pixel locate the assigned region. Apply the declared transform to the selection together with the source. Keep source tone, geometry, ink and protected samples.");
    }
    let forbidden_changes: Vec<_> = FORBIDDEN_CHANGES.iter().map(|s| (*s).to_owned()).collect();
    text.push_str(&format!(
        " Forbidden changes: {}.",
        forbidden_changes.join(", ")
    ));
    Ok(PromptPack {
        route,
        prompt: text,
        forbidden_changes,
    })
}
