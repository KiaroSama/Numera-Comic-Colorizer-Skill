#![forbid(unsafe_code)]
use clap::Parser;
use numera_comic_colorizer_cli::{cli::Cli, run};
use std::{
    io::{self, Write},
    process::ExitCode,
};

fn main() -> ExitCode {
    let cli = Cli::parse();
    let json = cli.json;
    let (value, code) = match run(cli) {
        Ok(value) => (value, ExitCode::SUCCESS),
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
