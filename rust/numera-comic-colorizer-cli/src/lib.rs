//! Command-line entry points and local workflow orchestration.
#![forbid(unsafe_code)]
mod character_import;
mod chroma;
pub mod cli;
mod cmd_batch;
mod cmd_cast;
mod cmd_compose;
mod cmd_core;
mod cmd_correspondence;
mod cmd_export;
mod cmd_guide;
mod cmd_guide_colors;
mod cmd_install;
mod cmd_mask_tools;
mod cmd_masks;
mod cmd_palette;
mod cmd_workflow;
mod files;
mod logging;
mod material_bindings;
mod pending_materials;
mod reviewed_uncertainty;

use cli::{Batch, Cli, Command, Jobs, Masks, Palette, Qa, References, Repair};
use colorizer_ir::{ColorizerResult, LogLevel};
use serde_json::Value;
use std::path::Path;

fn workspace(command: &Command) -> Option<&Path> {
    match command {
        Command::Cast { action } => Some(action.project()),
        Command::Guide {
            action: cli::Guide::Project { project, .. },
        } => Some(project),
        Command::Plan { project, .. }
        | Command::Compose { project, .. }
        | Command::Recolor { project, .. }
        | Command::Preview { project, .. }
        | Command::PrivateProof { project, .. }
        | Command::Export { project, .. }
        | Command::Resume { project }
        | Command::Status { project } => Some(project),
        Command::References {
            action:
                References::CorrespondencePrepare { project, .. }
                | References::CorrespondenceImport { project, .. }
                | References::Discover { project }
                | References::Ingest { project, .. }
                | References::CharacterImport { project, .. },
        } => Some(project),
        Command::Palette {
            action:
                Palette::Propose { project, .. }
                | Palette::Lock { project, .. }
                | Palette::RebindMaterials { project, .. }
                | Palette::Revise { project, .. },
        } => Some(project),
        Command::Masks {
            action:
                Masks::Build { project, .. }
                | Masks::Inspect { project, .. }
                | Masks::Revise { project, .. }
                | Masks::GuideColors { project, .. }
                | Masks::Refine { project, .. }
                | Masks::ImportDetections { project, .. }
                | Masks::Hints { project, .. },
        } => Some(project),
        Command::Jobs {
            action:
                Jobs::Prepare { project, .. }
                | Jobs::BeginAttempt { project, .. }
                | Jobs::Ingest { project, .. },
        } => Some(project),
        Command::Qa {
            action:
                Qa::Repair { project }
                | Qa::Check { project, .. }
                | Qa::ReviewPack { project, .. }
                | Qa::VerifyReview { project, .. }
                | Qa::Package { project, .. },
        } => Some(project),
        Command::Repair {
            action: Repair::Plan { project } | Repair::Reopen { project, .. },
        } => Some(project),
        Command::Batch {
            action:
                Batch::Plan { project, .. } | Batch::Merge { project, .. } | Batch::Status { project },
        } => Some(project),
        Command::Import { out, .. } => Some(out),
        Command::Doctor { .. }
        | Command::StorageReport { .. }
        | Command::Estimate { .. }
        | Command::Install { .. }
        | Command::Update { .. }
        | Command::Uninstall { .. } => None,
    }
}

pub fn strict_report_requested(cli: &Cli) -> bool {
    matches!(
        &cli.command,
        Command::Qa {
            action: Qa::Check {
                fail_on_defects: true,
                ..
            }
        }
    )
}

pub fn strict_report_failed(strict: bool, value: &Value) -> bool {
    strict
        && !value.as_array().is_some_and(|pages| {
            !pages.is_empty() && pages.iter().all(|page| page["passed"] == true)
        })
}

pub fn run(cli: Cli) -> ColorizerResult<Value> {
    let strict = strict_report_requested(&cli);
    let label = logging::command_label(&cli.command);
    let root = workspace(&cli.command).map(Path::to_path_buf);
    let logger = root.as_deref().and_then(|p| files::open(p).ok());
    logging::record(
        logger.as_ref(),
        LogLevel::Debug,
        &format!("{label}: Command started"),
    );
    let result = execute(cli.command);
    let logger = logger.or_else(|| root.as_deref().and_then(|p| files::open(p).ok()));
    match &result {
        Ok(value) if strict_report_failed(strict, value) => logging::record(
            logger.as_ref(),
            LogLevel::Warning,
            &format!("{label}: Strict report failed"),
        ),
        Ok(_) => logging::record(
            logger.as_ref(),
            LogLevel::Info,
            &format!("{label}: Command finished"),
        ),
        Err(error) => logging::record(
            logger.as_ref(),
            LogLevel::Error,
            &format!("{label}: {}", error.code()),
        ),
    }
    result
}
fn execute(command: Command) -> ColorizerResult<Value> {
    match command {
        Command::Doctor { device } => cmd_core::doctor(device),
        Command::Guide { action } => cmd_guide::run(action),
        Command::Import {
            input,
            out,
            pdf_dpi,
            max_pixels,
            reading_direction,
        } => cmd_core::import(input, &out, pdf_dpi, max_pixels, reading_direction),
        Command::References { action } => cmd_core::references(action),
        Command::Cast { action } => cmd_cast::run(action),
        Command::Palette { action } => cmd_palette::run(action),
        Command::Masks { action } => cmd_masks::run(action),
        Command::Plan {
            project,
            capabilities,
            mode,
        } => cmd_workflow::plan(&project, &capabilities, mode),
        Command::Jobs { action } => cmd_workflow::jobs(action),
        Command::StorageReport { project } => {
            files::value(colorizer_io::storage_report(&files::open(&project)?)?)
        }
        Command::Estimate {
            project,
            budget_mib,
            mode,
        } => cmd_compose::compose_estimate::run(&project, budget_mib, mode),
        Command::Compose {
            project,
            device,
            budget_mib,
            chroma_only,
            mode,
            jobs,
            adopt,
        } => cmd_compose::run(
            &project,
            device,
            budget_mib,
            mode,
            &jobs,
            chroma_only,
            adopt.as_deref(),
        ),
        Command::Qa { action } => cmd_export::qa(action),
        Command::Repair {
            action: Repair::Plan { project },
        } => cmd_export::repair(&project),
        Command::Repair {
            action: Repair::Reopen { project, page },
        } => cmd_export::reopen(&project, &page),
        Command::Recolor {
            project,
            character,
            state,
            palette,
        } => cmd_palette::recolor(&project, &character, &state, palette),
        Command::PrivateProof { project, out } => {
            let root = files::open(&project)?;
            let spec = colorizer_io::ExportSpec::new(colorizer_io::ExportFormat::Pdf, out);
            files::value(colorizer_io::export_private_pdf_proof(&root, &spec)?)
        }
        Command::Preview {
            project,
            out,
            format,
        } => cmd_export::export(
            &project,
            out,
            format,
            true,
            colorizer_io::ExportQuality::Lossless,
        ),
        Command::Export {
            project,
            out,
            format,
            quality,
        } => cmd_export::export(&project, out, format, false, quality.into()),
        Command::Batch { action } => cmd_batch::batch(action),
        Command::Resume { project } | Command::Status { project } => {
            cmd_workflow::recovery(&project)
        }
        Command::Install {
            source,
            destination,
            format,
            overwrite_modified,
        } => cmd_install::run(&source, destination, format, false, overwrite_modified),
        Command::Update {
            source,
            destination,
            format,
            overwrite_modified,
        } => cmd_install::run(&source, destination, format, true, overwrite_modified),
        Command::Uninstall { destination } => cmd_install::uninstall(destination),
    }
}
