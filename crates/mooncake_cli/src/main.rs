//! The `mooncake` command-line compiler.
//!
//! No subcommands exist yet; `build`, `check` and `ast` arrive with the phases they run.

use clap::Parser;

/// Compiles mooncake source to Roblox Luau.
#[derive(Debug, Parser)]
#[command(name = "mooncake", version, about)]
struct Cli {}

fn main() {
    Cli::parse();
}
