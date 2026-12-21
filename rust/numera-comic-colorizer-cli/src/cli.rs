use clap::{Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "numera-comic-colorizer",
    version,
    about = "Colorize manga, manhwa, manhua, and comics while preserving source artwork."
)]
pub struct Cli {
    #[arg(long, global = true)]
    pub json: bool,
    #[command(subcommand)]
    pub command: Command,
}
#[derive(Subcommand)]
pub enum Command {
    Guide {
        #[command(subcommand)]
        action: Guide,
    },
    Doctor {
        /// Select the compute backend to check. CPU skips GPU probing.
        #[arg(long, value_enum, default_value = "auto")]
        device: Device,
    },
    Import {
        input: PathBuf,
        #[arg(
            long,
            help = "Destination directory; the project is created under its work/ subdirectory"
        )]
        out: PathBuf,
        #[arg(long)]
        pdf_dpi: Option<f32>,
        #[arg(long)]
        max_pixels: Option<u64>,
        #[arg(long, value_enum, value_name = "ltr|rtl")]
        reading_direction: Option<ReadingDirection>,
    },
    References {
        #[command(subcommand)]
        action: References,
    },
    Cast {
        #[command(subcommand)]
        action: Cast,
    },
    Palette {
        #[command(subcommand)]
        action: Palette,
    },
    Masks {
        #[command(subcommand)]
        action: Masks,
    },
    Plan {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        capabilities: PathBuf,
        #[arg(long, value_enum, default_value = "region-flat")]
        mode: Mode,
    },
    Jobs {
        #[command(subcommand)]
        action: Jobs,
    },
    /// Report work directory sizes without modifying project files.
    StorageReport {
        #[arg(long)]
        project: PathBuf,
    },
    /// Estimate managed CPU and GPU buffers without composing any pages.
    Estimate {
        #[arg(long)]
        project: PathBuf,
        #[arg(long, default_value_t = 512)]
        budget_mib: u64,
        #[arg(long, value_enum, default_value = "region-flat")]
        mode: Mode,
    },
    Compose {
        #[arg(long)]
        project: PathBuf,
        #[arg(long, value_enum, default_value = "auto")]
        device: Device,
        /// Limit managed page buffers, including CPU strips and GPU tiles, in MiB.
        #[arg(long, default_value_t = 512)]
        budget_mib: u64,
        /// Use the smooth host field for chroma while retaining the approved local tone.
        #[arg(long)]
        chroma_only: bool,
        #[arg(long, value_enum, default_value = "region-flat")]
        mode: Mode,
        /// Select a verified smooth-field candidate. Repeat for different pages.
        #[arg(long = "job", value_name = "JOB_ID")]
        jobs: Vec<String>,
        /// Adopt matching renders from an explicitly accepted batch handoff.
        #[arg(long, value_name = "RECEIPT")]
        adopt: Option<PathBuf>,
    },
    Qa {
        #[command(subcommand)]
        action: Qa,
    },
    Repair {
        #[command(subcommand)]
        action: Repair,
    },
    Recolor {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        character: String,
        #[arg(long)]
        state: String,
        #[arg(long)]
        palette: u64,
    },
    /// Save an unfinished private PDF to a fresh .proof.pdf path after cast approval.
    PrivateProof {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    Preview {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, value_parser = preview_format_parser())]
        format: Option<Format>,
    },
    Export {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, value_enum)]
        format: Option<Format>,
        #[arg(long, value_enum, default_value = "lossless")]
        quality: Quality,
    },
    Batch {
        #[command(subcommand)]
        action: Batch,
    },
    Resume {
        #[arg(long)]
        project: PathBuf,
    },
    Status {
        #[arg(long)]
        project: PathBuf,
    },
    Install {
        #[arg(long)]
        source: PathBuf,
        #[command(flatten)]
        destination: InstallDestination,
        /// Layout for --target. Aliases include cline, factory-droid, grok-build,
        /// mistral-vibe, nanobot, openclaw and qwen-code.
        #[arg(long, value_enum, requires = "target")]
        format: Option<InstallFormat>,
        #[arg(long)]
        overwrite_modified: bool,
    },
    Update {
        #[arg(long)]
        source: PathBuf,
        #[command(flatten)]
        destination: InstallDestination,
        /// Layout for --target. Aliases include cline, factory-droid, grok-build,
        /// mistral-vibe, nanobot, openclaw and qwen-code.
        #[arg(long, value_enum, requires = "target")]
        format: Option<InstallFormat>,
        #[arg(long)]
        overwrite_modified: bool,
    },
    Uninstall {
        #[command(flatten)]
        destination: InstallDestination,
    },
}
#[derive(Clone, Copy, ValueEnum)]
pub enum ReadingDirection {
    Ltr,
    Rtl,
}

impl From<ReadingDirection> for colorizer_io::ReadingDirection {
    fn from(value: ReadingDirection) -> Self {
        match value {
            ReadingDirection::Ltr => Self::LeftToRight,
            ReadingDirection::Rtl => Self::RightToLeft,
        }
    }
}

#[derive(Subcommand)]
pub enum References {
    /// Prepare visual evidence from whole work-relative character images and editable pages.
    CorrespondencePrepare {
        #[arg(long)]
        project: PathBuf,
        /// Target-free catalog. Its image paths are relative to the project work directory.
        #[arg(long)]
        sources: PathBuf,
        #[arg(long, required = true)]
        page: Vec<String>,
        /// One-based selection of up to 256 labels, in page ID and numeric label order.
        #[arg(long, default_value_t = 1)]
        batch: usize,
        /// Maximum labels per packet (1..256). Lower this for small host input budgets.
        #[arg(long, default_value_t = 256)]
        batch_size: usize,
    },
    /// Validate original-space matches against their packet and stage a provisional palette.
    CorrespondenceImport {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        proposal: PathBuf,
    },
    /// Propose character colors and material guidance from assigned local image crops.
    CharacterImport {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        manifest: PathBuf,
    },
    Discover {
        #[arg(long)]
        project: PathBuf,
    },
    Ingest {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        manifest: PathBuf,
        #[arg(long, value_name = "CHARACTER[:STATE]", requires = "search_round_id")]
        record_search_round: Option<String>,
        #[arg(
            long,
            requires = "record_search_round",
            help = "Stable ID for a completed search submission"
        )]
        search_round_id: Option<String>,
    },
}
#[derive(Subcommand)]
pub enum Cast {
    /// Declare the full roster of character appearances in the imported source.
    Scope {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        roster: PathBuf,
    },
    /// Report which of the six views have measured source evidence.
    Plan {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        manifest: PathBuf,
    },
    /// Retain the original color sheet and its source images.
    Register {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        sheet: PathBuf,
    },
    /// Print the exact cast packet for human inspection.
    ApprovalPacket {
        #[arg(long)]
        project: PathBuf,
    },
    /// Record the human's explicit decision on the current packet.
    HumanApprove {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        receipt: PathBuf,
    },
    /// Report whether the current cast has been approved.
    Status {
        #[arg(long)]
        project: PathBuf,
    },
}

impl Cast {
    pub(crate) fn project(&self) -> &std::path::Path {
        match self {
            Self::Scope { project, .. }
            | Self::Plan { project, .. }
            | Self::Register { project, .. }
            | Self::ApprovalPacket { project }
            | Self::HumanApprove { project, .. }
            | Self::Status { project } => project,
        }
    }
}

#[derive(Subcommand)]
pub enum Palette {
    /// Reconfirm only material region assignments across multiple character states.
    RebindMaterials {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        file: Option<PathBuf>,
    },
    Propose {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        file: Option<PathBuf>,
    },
    Lock {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        file: Option<PathBuf>,
    },
    /// Approve a staged appearance, revise an explicit full palette, or edit a locked swatch.
    Revise {
        #[arg(long)]
        project: PathBuf,
        /// Explicit full palette. Only the named appearance may differ.
        #[arg(long)]
        file: Option<PathBuf>,
        /// Publish this appearance from the current proposal and retain the remaining edits.
        #[arg(long, conflicts_with_all = ["file", "swatch"])]
        from_staged: bool,
        #[arg(long)]
        character: String,
        #[arg(long)]
        state: String,
        #[arg(long)]
        swatch: Option<String>,
    },
}
#[derive(Subcommand)]
pub enum Masks {
    /// Apply reviewed source-coordinate guide colors to existing editable regions.
    GuideColors {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        page: String,
        #[arg(long)]
        manifest: PathBuf,
    },
    /// Split editable regions using contracted light cores and gap-aware regrowth.
    Refine {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        page: String,
        #[arg(long, default_value_t = 2, value_parser = clap::value_parser!(u8).range(1..=16))]
        radius: u8,
        #[arg(long, default_value_t = 32)]
        ink_threshold: u8,
    },
    /// Import source-coordinate text, balloon, or segmentation proposals into U.
    ImportDetections {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        page: String,
        #[arg(long)]
        manifest: PathBuf,
    },
    /// Emit source-coordinate color hints and coverage for approved region swatches.
    Hints {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        page: String,
        #[arg(long, value_name = "PIXELS", value_parser = clap::value_parser!(u32).range(1..))]
        spacing: Option<u32>,
    },
    Build {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        page: Option<String>,
    },
    Inspect {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        page: Option<String>,
    },
    Revise {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        page: String,
        #[arg(long)]
        r#override: PathBuf,
        #[arg(long)]
        reason: Option<String>,
    },
}
#[derive(Subcommand)]
pub enum Jobs {
    Prepare {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        capabilities: PathBuf,
        #[arg(long, value_enum, default_value = "region-flat")]
        mode: Mode,
        #[arg(long, value_name = "WIDTHxHEIGHT", allow_hyphen_values = true)]
        target_size: Option<String>,
    },
    BeginAttempt {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        job: String,
        #[arg(long)]
        capabilities: PathBuf,
    },
    Ingest {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        result: PathBuf,
    },
}
#[derive(Subcommand)]
pub enum Qa {
    Repair {
        #[arg(long)]
        project: PathBuf,
    },
    Check {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        page: Option<String>,
        #[arg(long)]
        policy: Option<PathBuf>,
        /// Write the full QA report and exit unsuccessfully if any page fails.
        #[arg(long)]
        fail_on_defects: bool,
    },
    ReviewPack {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        page: Option<String>,
    },
    VerifyReview {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        ledger: Option<PathBuf>,
    },
    Package {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        package: PathBuf,
    },
}
#[derive(Subcommand)]
pub enum Repair {
    Plan {
        #[arg(long)]
        project: PathBuf,
    },
    Reopen {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        page: String,
    },
}
#[derive(Subcommand)]
pub enum Batch {
    Plan {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        shards: Option<usize>,
        /// JSON array of role and authority settings, one per shard in source order.
        #[arg(long)]
        assignments: Option<PathBuf>,
    },
    Merge {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        shards: Option<usize>,
    },
    Status {
        #[arg(long)]
        project: PathBuf,
    },
}
#[derive(Clone, Copy, ValueEnum)]
pub enum Mode {
    RegionFlat,
    SmoothField,
}
impl From<Mode> for colorizer_ir::ColorMode {
    fn from(v: Mode) -> Self {
        match v {
            Mode::RegionFlat => Self::RegionFlat,
            Mode::SmoothField => Self::SmoothField,
        }
    }
}
#[derive(Clone, Copy, ValueEnum)]
pub enum Device {
    Auto,
    Gpu,
    Cpu,
}
impl From<Device> for colorizer_gpu::DevicePreference {
    fn from(v: Device) -> Self {
        match v {
            Device::Auto => Self::Auto,
            Device::Gpu => Self::Gpu,
            Device::Cpu => Self::Cpu,
        }
    }
}
#[derive(Clone, Copy, ValueEnum)]
pub enum Format {
    PngDir,
    Cbz,
    Pdf,
}
fn preview_format_parser() -> impl clap::builder::TypedValueParser<Value = Format> {
    use clap::builder::{PossibleValue, PossibleValuesParser, TypedValueParser};
    // Keep the structured refusal for callers that already supply a delivery format.
    PossibleValuesParser::new([
        PossibleValue::new("png-dir"),
        PossibleValue::new("cbz").hide(true),
        PossibleValue::new("pdf").hide(true),
    ])
    .try_map(|name: String| Format::from_str(&name, false))
}
impl From<Format> for colorizer_io::ExportFormat {
    fn from(v: Format) -> Self {
        match v {
            Format::PngDir => Self::PngDir,
            Format::Cbz => Self::Cbz,
            Format::Pdf => Self::Pdf,
        }
    }
}
#[derive(Clone, Copy, ValueEnum)]
pub enum Quality {
    VeryLow,
    Low,
    Medium,
    High,
    Lossless,
}
impl From<Quality> for colorizer_io::ExportQuality {
    fn from(value: Quality) -> Self {
        match value {
            Quality::VeryLow => Self::VeryLow,
            Quality::Low => Self::Low,
            Quality::Medium => Self::Medium,
            Quality::High => Self::High,
            Quality::Lossless => Self::Lossless,
        }
    }
}
#[derive(clap::Args)]
#[command(group(clap::ArgGroup::new("location").required(true).args(["target","project","skills_dir"])))]
pub struct InstallDestination {
    /// Plugin or binary root. Install and update require --format here.
    #[arg(long)]
    pub target: Option<PathBuf>,
    /// Project that should discover the two standalone skills.
    #[arg(long, requires = "client")]
    pub project: Option<PathBuf>,
    #[arg(long, value_enum, requires = "project")]
    pub client: Option<SkillClient>,
    /// Copy the two complete skill directories directly here.
    #[arg(long)]
    pub skills_dir: Option<PathBuf>,
    /// List changes without recovering a pending transaction or writing files.
    #[arg(long)]
    pub preview: bool,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum SkillClient {
    #[value(alias = "claude-code")]
    Claude,
    Codex,
    Cursor,
    Kiro,
    Cline,
    Hermes,
    #[value(name = "opencode")]
    OpenCode,
    Antigravity,
    Copilot,
    #[value(name = "vscode")]
    VsCode,
    Pi,
    Gemini,
    #[value(name = "openclaw")]
    OpenClaw,
    #[value(alias = "qwen-code")]
    Qwen,
    #[value(alias = "grok")]
    GrokBuild,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum InstallFormat {
    AgentPlugins,
    #[value(aliases = ["cline", "grok-build", "mistral-vibe", "nanobot", "openclaw"])]
    AgentBundle,
    #[value(alias = "factory-droid")]
    ClaudeCode,
    Codex,
    Cursor,
    Antigravity,
    Copilot,
    Devin,
    Hermes,
    Kimi,
    Kiro,
    Muse,
    Gemini,
    #[value(alias = "qwen-code")]
    Qwen,
    Pi,
    #[value(name = "opencode", alias = "open-code")]
    OpenCode,
    #[value(name = "opencode-config")]
    OpenCodeConfig,
    SkillsOnly,
    PortableBinary,
}
impl From<InstallFormat> for colorizer_install::PluginFormat {
    fn from(v: InstallFormat) -> Self {
        match v {
            InstallFormat::AgentPlugins => Self::AgentPlugins,
            InstallFormat::AgentBundle => Self::AgentBundle,
            InstallFormat::ClaudeCode => Self::ClaudeCode,
            InstallFormat::Codex => Self::Codex,
            InstallFormat::Cursor => Self::Cursor,
            InstallFormat::Antigravity => Self::Antigravity,
            InstallFormat::Copilot => Self::Copilot,
            InstallFormat::Devin => Self::Devin,
            InstallFormat::Hermes => Self::Hermes,
            InstallFormat::Kimi => Self::Kimi,
            InstallFormat::Kiro => Self::Kiro,
            InstallFormat::Muse => Self::Muse,
            InstallFormat::Gemini => Self::Gemini,
            InstallFormat::Qwen => Self::Qwen,
            InstallFormat::Pi => Self::Pi,
            InstallFormat::OpenCode => Self::OpenCode,
            InstallFormat::OpenCodeConfig => Self::OpenCodeConfig,
            InstallFormat::SkillsOnly => Self::SkillsOnly,
            InstallFormat::PortableBinary => Self::PortableBinary,
        }
    }
}

#[derive(Subcommand)]
pub enum Guide {
    /// Register a donor color field to a source-bound target page.
    Project {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        page: String,
        #[arg(long)]
        donor_project: PathBuf,
        #[arg(long)]
        donor_page: String,
        /// Limit managed projection buffers in MiB.
        #[arg(long, default_value_t = 512)]
        budget_mib: u64,
        #[arg(long)]
        request: PathBuf,
    },
}
