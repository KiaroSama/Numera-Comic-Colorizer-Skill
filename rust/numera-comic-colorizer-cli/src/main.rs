#![forbid(unsafe_code)]
use clap::Parser;
use numera_comic_colorizer_cli::{
    cli::{Cli, Command, Qa},
    run,
};
use std::{
    io::{self, Write},
    process::ExitCode,
};

fn main() -> ExitCode {
    // Keep the logo in stripped binaries without a native resource table.
    #[cfg(not(all(windows, target_env = "msvc")))]
    std::hint::black_box(include_bytes!("../../../assets/Logo.png"));

    let cli = Cli::parse();
    let json = cli.json;
    let fail_on_defects = matches!(
        &cli.command,
        Command::Qa {
            action: Qa::Check {
                fail_on_defects: true,
                ..
            }
        }
    );
    let (value, code) = match run(cli) {
        Ok(value) => {
            let failed = fail_on_defects
                && !value.as_array().is_some_and(|pages| {
                    !pages.is_empty() && pages.iter().all(|page| page["passed"] == true)
                });
            (
                value,
                if failed {
                    ExitCode::FAILURE
                } else {
                    ExitCode::SUCCESS
                },
            )
        }
        Err(error) => {
            if !json {
                eprintln!("{}: {error}", error.code());
                return ExitCode::FAILURE;
            }
            (
                serde_json::json!({"ok":false,"code":error.code(),"message":error.to_string()}),
                ExitCode::FAILURE,
            )
        }
    };
    let result = if json {
        serde_json::to_writer(io::stdout().lock(), &value)
    } else {
        serde_json::to_writer_pretty(io::stdout().lock(), &value)
    };
    if let Err(e) = result {
        eprintln!("Could not write command output: {e}");
        return ExitCode::FAILURE;
    }
    if let Err(e) = writeln!(io::stdout().lock()) {
        eprintln!("Could not finish command output: {e}");
        return ExitCode::FAILURE;
    }
    code
}
