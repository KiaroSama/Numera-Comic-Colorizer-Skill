#![forbid(unsafe_code)]
use clap::Parser;
use numera_comic_colorizer_cli::{cli::Cli, run, strict_report_failed, strict_report_requested};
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
    let fail_on_defects = strict_report_requested(&cli);
    let (value, code) = match run(cli) {
        Ok(value) => {
            let failed = strict_report_failed(fail_on_defects, &value);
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
            let mut value =
                serde_json::json!({"ok":false,"code":error.code(),"message":error.to_string()});
            if let Some(reason) = error.installer_reason() {
                value["installer_reason"] = serde_json::json!(reason);
            }
            (value, ExitCode::FAILURE)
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
