use std::process::ExitCode;

use clap::Parser;

fn main() -> ExitCode {
    let cli = bystrex_cli::Cli::parse();
    match bystrex_cli::run(cli) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}
