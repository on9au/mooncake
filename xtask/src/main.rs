//! Development tasks, run with `cargo xtask <task>`.
//!
//! * `gen-bindings [--dump <path>] [--defs <path>] [--classes <A,B,…>]` regenerates
//!   `bindings/engine.d.mc` from the Roblox API dump and luau-lsp's Roblox definitions
//!   (DESIGN.md §5). They default to `$MOONCAKE_API_DUMP` and `$MOONCAKE_ROBLOX_DEFS`, which the
//!   dev shell pins, and the classes to every class the definitions declare.
//! * `gen-editors` regenerates the editor files derived from the compiler, such as the Neovim
//!   syntax file (DESIGN.md §13.2).

mod bindings;
mod luau_defs;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let Some((task, rest)) = args.split_first() else {
        return Err(usage());
    };
    match task.as_str() {
        "gen-bindings" => gen_bindings(rest),
        "gen-editors" => gen_editors(rest),
        _ => Err(usage()),
    }
}

fn usage() -> String {
    "usage: cargo xtask gen-bindings [--dump <path>] [--defs <path>] [--classes <A,B,…>]\n       cargo xtask gen-editors".to_owned()
}

/// A path from a flag, or else from an environment variable the dev shell sets.
fn path_or_env(given: Option<PathBuf>, flag: &str, var: &str) -> Result<PathBuf, String> {
    match given {
        Some(path) => Ok(path),
        None => std::env::var_os(var)
            .map(PathBuf::from)
            .ok_or_else(|| format!("no {flag} given and ${var} isn't set (run in `nix develop`)")),
    }
}

fn gen_bindings(args: &[String]) -> Result<(), String> {
    let mut dump: Option<PathBuf> = None;
    let mut defs: Option<PathBuf> = None;
    let mut classes: Option<Vec<String>> = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let value = rest.next().ok_or_else(usage)?;
        match arg.as_str() {
            "--dump" => dump = Some(PathBuf::from(value)),
            "--defs" => defs = Some(PathBuf::from(value)),
            "--classes" => classes = Some(value.split(',').map(str::to_owned).collect()),
            _ => return Err(usage()),
        }
    }
    let dump = path_or_env(dump, "--dump", "MOONCAKE_API_DUMP")?;
    let defs = path_or_env(defs, "--defs", "MOONCAKE_ROBLOX_DEFS")?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or("xtask has no parent directory")?
        .to_owned();
    let bindings_dir = root.join("bindings");
    let read = |path: &Path| {
        std::fs::read_to_string(path).map_err(|err| format!("{}: {err}", path.display()))
    };
    let input = bindings::Input {
        dump: read(&dump)?,
        overrides: read(&bindings_dir.join("overrides.toml"))?,
        defs: read(&defs)?,
        classes,
    };
    let output = bindings::generate(&input).map_err(|err| err.to_string())?;
    let out_path = bindings_dir.join("engine.d.mc");
    std::fs::write(&out_path, output).map_err(|err| format!("{}: {err}", out_path.display()))?;
    println!("wrote {}", out_path.display());
    Ok(())
}

/// Writes the editor files generated from the compiler (DESIGN.md §13.2).
fn gen_editors(args: &[String]) -> Result<(), String> {
    if !args.is_empty() {
        return Err(usage());
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or("xtask has no parent directory")?
        .to_owned();
    let path = root.join(mooncake_lsp::editors::VIM_SYNTAX_PATH);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    }
    std::fs::write(&path, mooncake_lsp::editors::vim_syntax())
        .map_err(|err| format!("{}: {err}", path.display()))?;
    println!("wrote {}", path.display());
    Ok(())
}
