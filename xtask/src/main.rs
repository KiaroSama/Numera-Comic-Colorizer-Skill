#![forbid(unsafe_code)]

mod eval_cases;
mod eval_cases_domain;
mod eval_cases_review;
mod evaluate;
mod licenses;
mod package;
mod verify;

use clap::{Parser, Subcommand};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Parser)]
struct Cli {
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    Verify,
    /// Verify the repository and produce both reports with one release graph check.
    Hygiene,
    /// Verify one private A22 bundle without running the offline matrix.
    VerifyLive {
        manifest: PathBuf,
    },
    Package {
        #[arg(long)]
        target: String,
        #[arg(long)]
        binary: Option<PathBuf>,
        #[arg(long, visible_alias = "out")]
        out_dir: PathBuf,
        #[arg(long, default_value = env!("CARGO_PKG_VERSION"))]
        version: String,
        #[arg(long)]
        source_sha: Option<String>,
    },
    DependencyReport {
        #[arg(long)]
        out: Option<PathBuf>,
    },
    Licenses {
        #[arg(long)]
        out: Option<PathBuf>,
    },
    Evaluate {
        /// Read evaluation fixtures from this source checkout.
        #[arg(long)]
        workspace_root: Option<PathBuf>,
        #[arg(
            long,
            conflicts_with = "live_results",
            required_unless_present = "live_results"
        )]
        offline: bool,
        #[arg(long)]
        live_results: Option<PathBuf>,
        #[arg(long)]
        out: Option<PathBuf>,
        #[arg(long, value_enum, default_value = "auto")]
        device: evaluate::Device,
    },
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let file = fs::File::open(path)?;
    if file.metadata()?.len() > 16 << 20 {
        return Err(format!("JSON exceeds size limit: {}", path.display()).into());
    }
    Ok(serde_json::from_reader(std::io::BufReader::new(file))?)
}

fn local(root: &Path, name: &str) -> Result<PathBuf> {
    let name = name.strip_prefix("./").unwrap_or(name);
    if name.is_empty()
        || name.contains(['\\', ':'])
        || Path::new(name)
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(format!("invalid relative path: {name}").into());
    }
    let mut resolved = root.to_path_buf();
    for component in Path::new(name).components() {
        resolved.push(component);
        if fs::symlink_metadata(&resolved)?.file_type().is_symlink() {
            return Err(format!("symlink is not an asset: {name}").into());
        }
    }
    let resolved = resolved.canonicalize()?;
    if !resolved.starts_with(root) {
        return Err(format!("path leaves its root: {name}").into());
    }
    Ok(resolved)
}

fn emit(value: &impl Serialize, out: Option<&Path>) -> Result<()> {
    let mut text = serde_json::to_string_pretty(value)?;
    text.push('\n');
    if let Some(path) = out {
        fs::write(path, text)?;
    } else {
        print!("{text}");
    }
    Ok(())
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    if let Command::VerifyLive { manifest } = &cli.command {
        return evaluate::verify_live(manifest);
    }
    let root = match &cli.command {
        Command::Evaluate {
            workspace_root: Some(root),
            ..
        } => root.to_path_buf(),
        _ => Path::new(env!("CARGO_MANIFEST_DIR")).join(".."),
    }
    .canonicalize()?;
    match cli.command {
        Command::Verify => verify::run(&root, cli.json),
        Command::Hygiene => licenses::hygiene(&root, cli.json),
        Command::VerifyLive { .. } => {
            unreachable!("verify-live dispatched before workspace lookup")
        }
        Command::Package {
            target,
            binary,
            out_dir,
            version,
            source_sha,
        } => package::run(
            &root,
            &target,
            binary.as_deref(),
            &out_dir,
            &version,
            source_sha.as_deref(),
            cli.json,
        ),
        Command::DependencyReport { out } => {
            licenses::dependencies(&root, out.as_deref(), cli.json)
        }
        Command::Licenses { out } => licenses::run(&root, out.as_deref(), cli.json),
        Command::Evaluate {
            live_results,
            out,
            device,
            ..
        } => evaluate::run(&root, live_results.as_deref(), out.as_deref(), device),
    }
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("xtask: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
