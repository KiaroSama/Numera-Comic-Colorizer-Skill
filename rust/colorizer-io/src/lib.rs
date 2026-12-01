#![forbid(unsafe_code)]

mod archive;
mod export;
mod images;
mod import;
mod metadata;
mod order;
mod output_directory;
mod package;
mod pdf;

pub use export::{
    ExportFormat, ExportQuality, ExportSpec, export_current_project, export_preview, export_project,
};
pub use images::{decode_character_image, read_character_image};
pub use import::{ImportOptions, InputSpec, ReadingDirection, import_project};
pub use order::{is_spread, natural_cmp};
pub use package::{PackageReport, verify_package};

use colorizer_ir::ColorizerError;

fn invalid(message: impl Into<String>) -> ColorizerError {
    ColorizerError::Validation(message.into())
}
