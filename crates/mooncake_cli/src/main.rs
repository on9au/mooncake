//! The `mooncake` command-line compiler.

use std::collections::BTreeSet;
use std::env;
use std::io::{self, IsTerminal, Write};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use mooncake_driver::{BuildOptions, BuildReport, LowerOptions, Project};
use mooncake_span::ColorChoice;

/// Compiles mooncake source to Roblox Luau.
#[derive(Debug, Parser)]
#[command(name = "mooncake", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Compiles the project's `.mc` files to `.luau` files with source maps.
    Build {
        /// End each statement's first line with a `-- file.mc:12` comment.
        #[arg(long)]
        line_comments: bool,
    },
    /// Checks the project for errors without writing any output.
    Check,
    /// Explains a diagnostic code, such as E0006.
    Explain {
        /// The code from the diagnostic, as in `error[E0006]`.
        code: String,
    },
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Build { line_comments } => build(BuildOptions {
            lower: LowerOptions { line_comments },
            write: true,
        }),
        Command::Check => build(BuildOptions {
            lower: LowerOptions::default(),
            write: false,
        }),
        Command::Explain { code } => explain(&code),
    }
}

fn build(options: BuildOptions) -> ExitCode {
    let result = env::current_dir()
        .map_err(|err| format!("cannot read the current directory: {err}"))
        .and_then(|dir| Project::discover(&dir).map_err(|err| err.to_string()))
        .and_then(|project| {
            mooncake_driver::build(&project, options).map_err(|err| err.to_string())
        });
    let report = match result {
        Ok(report) => report,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::FAILURE;
        }
    };
    // Reporting is best effort: a closed stderr shouldn't turn a good build into a failure.
    let _ = print_report(&report, options);
    if report.failed() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn print_report(report: &BuildReport, options: BuildOptions) -> io::Result<()> {
    let mut stderr = io::stderr().lock();
    let color = if stderr.is_terminal() && env::var_os("NO_COLOR").is_none() {
        ColorChoice::Always
    } else {
        ColorChoice::Never
    };
    for diagnostic in &report.diagnostics {
        diagnostic.write(&report.db, color, &mut stderr)?;
    }
    for unsupported in &report.unsupported {
        let span = unsupported.span;
        let at = report.db.line_col(span.file(), span.start());
        writeln!(
            stderr,
            "error: {}:{}:{}: {unsupported}",
            report.db.name(span.file()),
            at.line + 1,
            at.col + 1
        )?;
    }
    let codes: BTreeSet<&str> = report
        .diagnostics
        .iter()
        .map(|d| d.code().as_str())
        .collect();
    match codes.len() {
        0 => {}
        1 => {
            let code = codes.first().copied().unwrap_or_default();
            writeln!(
                stderr,
                "For more information about this error, run `mooncake explain {code}`."
            )?;
        }
        _ => {
            let mut list: Vec<&str> = codes.into_iter().collect();
            let last = list.pop().unwrap_or_default();
            writeln!(
                stderr,
                "For more information about {} and {last}, run `mooncake explain <code>`.",
                list.join(", ")
            )?;
        }
    }
    let verb = if options.write { "built" } else { "checked" };
    let files = report.files;
    let plural = if files == 1 { "" } else { "s" };
    if report.failed() {
        writeln!(stderr, "error: {files} file{plural} {verb} with errors")?;
    } else {
        writeln!(stderr, "{verb} {files} file{plural}")?;
    }
    Ok(())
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
