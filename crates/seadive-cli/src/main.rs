#![forbid(unsafe_code)]

use std::io::Write;
use std::process::ExitCode;

use clap::Parser;
use seadive_cli::{Cli, run_cli};

fn main() -> ExitCode {
    let cli = Cli::parse();
    let mut stdout = std::io::stdout().lock();

    if let Err(err) = run_cli(cli, |key| std::env::var(key).ok(), &mut stdout, true) {
        let _ = writeln!(std::io::stderr(), "error: {err:#}");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}
