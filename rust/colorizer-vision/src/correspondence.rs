use colorcore_rs::{
    CanonicalImage, CorrespondenceMetrics, CorrespondenceThresholds, MaskBuffers, RegionColorPlan,
    check_proposal_spatial_correspondence,
};
use colorizer_ir::{
    ColorizerError, ColorizerResult, DefectCode, DefectFinding, FindingSeverity, PageId,
};

#[derive(Clone, Debug)]
pub struct CorrespondenceReport {
    pub metrics: Option<CorrespondenceMetrics>,
    pub findings: Vec<DefectFinding>,
}

pub fn check_correspondence(
    page_id: &PageId,
    source: &CanonicalImage,
    candidate: &CanonicalImage,
    masks: &MaskBuffers,
    plan: &RegionColorPlan,
    thresholds: &CorrespondenceThresholds,
) -> ColorizerResult<CorrespondenceReport> {
    let finding = |code, message: &str, measured_value, threshold| DefectFinding {
        code,
        severity: FindingSeverity::HardFail,
        page_id: page_id.clone(),
        region_id: None,
        message: message.into(),
        measured_value,
        threshold,
    };
    if candidate.dimensions() != source.dimensions() || candidate.bit_depth() != source.bit_depth()
    {
        return Ok(CorrespondenceReport {
            metrics: None,
            findings: vec![finding(
                DefectCode::CropAlignmentFailed,
                "Candidate dimensions or sample encoding differ from the source.",
                None,
                None,
            )],
        });
    }
    let m = check_proposal_spatial_correspondence(source, candidate, masks, plan, thresholds)
        .map_err(|e| ColorizerError::Validation(e.to_string()))?;
    let mut findings = Vec::new();
    for (count, code, message) in [
        (
            m.novel_chromatic_edges,
            DefectCode::NewChromaContour,
            "Candidate introduces a chromatic contour unsupported by source geometry.",
        ),
        (
            m.region_color_outliers,
            DefectCode::WrongCharacterState,
            "Candidate color differs from the locked region color plan.",
        ),
        (
            m.protected_changed_pixels,
            DefectCode::ColorBleed,
            "Candidate changed pixels outside the permitted edit area.",
        ),
        (
            m.ink_detail_losses,
            DefectCode::InkDetailLost,
            "Candidate weakens source ink details.",
        ),
        (
            m.structure_edge_mismatches,
            DefectCode::CropAlignmentFailed,
            "Candidate structure does not align with source edges.",
        ),
    ] {
        if count != 0 {
            findings.push(finding(code, message, Some(count as f64), Some(0.)));
        }
    }
    if m.screentone_drift_exceeded {
        findings.push(finding(
            DefectCode::ScreentoneChanged,
            "Candidate changes screentone energy.",
            Some(f64::from(m.screentone_energy_drift)),
            Some(f64::from(thresholds.maximum_energy_drift)),
        ));
    }
    Ok(CorrespondenceReport {
        metrics: Some(m),
        findings,
    })
}
