use colorizer_ir::{
    CapabilitySupport::*, ColorMode, ColorizerError, ColorizerResult, HostCapabilities,
    SCHEMA_VERSION,
};
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteSelection {
    SourceEditNativeMask,
    SourceConditionedLocalMask,
    PaletteOnlyFallback,
    AwaitingHostRender,
}
pub fn select_capability_route(
    caps: &HostCapabilities,
    _requested_mode: ColorMode,
    ref_count: usize,
) -> ColorizerResult<RouteSelection> {
    use RouteSelection::*;
    if caps.schema_version != SCHEMA_VERSION {
        return Err(ColorizerError::SchemaVersion(caps.schema_version));
    }
    if ref_count != 0
        && caps
            .max_references
            .is_none_or(|limit| ref_count > limit as usize)
        || caps.original_retrieval == Unsupported
    {
        return Ok(AwaitingHostRender);
    }
    Ok(match (caps.source_edit, caps.native_mask) {
        (Supported, Supported) => SourceEditNativeMask,
        (Supported, _) => SourceConditionedLocalMask,
        (Unsupported, _) => PaletteOnlyFallback,
        (Unknown, _) => AwaitingHostRender,
    })
}
