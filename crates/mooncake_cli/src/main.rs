//! The `mooncake` command-line compiler.
//!
//! `build`, `check` and `ast` arrive with the phases they run.

use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// Compiles mooncake source to Roblox Luau.
#[derive(Debug, Parser)]
#[command(name = "mooncake", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Explains a diagnostic code, such as E0006.
    Explain {
        /// The code from the diagnostic, as in `error[E0006]`.
        code: String,
    },
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Explain { code } => explain(&code),
    }
}

fn explain(code: &str) -> ExitCode {
    match mooncake_driver::explain(code) {
        Some(doc) => {
            print!("{}", doc.explanation());
            ExitCode::SUCCESS
        }
        None => {
            eprintln!("error: `{code}` is not a mooncake diagnostic code");
            ExitCode::FAILURE
        }
    }
}
