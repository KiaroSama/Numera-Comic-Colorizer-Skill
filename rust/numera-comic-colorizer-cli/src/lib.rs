//! Command-line entry points and local workflow orchestration.
#![forbid(unsafe_code)]
mod character_import;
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
        Command::Doctor
        | Command::Install { .. }
        | Command::Update { .. }
        | Command::Uninstall { .. } => None,
    }
}

pub fn run(cli: Cli) -> ColorizerResult<Value> {
    let root = workspace(&cli.command).map(Path::to_path_buf);
    let logger = root.as_deref().and_then(|p| files::open(p).ok());
    logging::record(logger.as_ref(), LogLevel::Debug, "Command started")?;
    let result = execute(cli.command);
    let logger = logger.or_else(|| root.as_deref().and_then(|p| files::open(p).ok()));
    match &result {
        Ok(_) => logging::record(logger.as_ref(), LogLevel::Info, "Command finished")?,
        Err(error) => {
            if logging::record(logger.as_ref(), LogLevel::Error, error.code()).is_err() {
                eprintln!("[WARNING] Could not write the command log.");
            }
        }
    }
    result
}
fn execute(command: Command) -> ColorizerResult<Value> {
    match command {
        Command::Doctor => cmd_core::doctor(),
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
        Command::Compose {
            project,
            device,
            budget_mib,
            mode,
        } => cmd_compose::run(&project, device, budget_mib, mode),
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
