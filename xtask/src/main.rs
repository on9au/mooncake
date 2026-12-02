//! Development tasks, run with `cargo xtask <task>`.
//!
//! * `gen-bindings [--dump <path>] [--classes <A,B,…>]` regenerates `bindings/engine.d.mc` from the
//!   Roblox API dump (DESIGN.md §5). The dump defaults to `$MOONCAKE_API_DUMP`, which the dev shell
//!   pins, and the classes to the `classes` list in `bindings/overrides.toml`.

mod bindings;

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
        _ => Err(usage()),
    }
}

fn usage() -> String {
    "usage: cargo xtask gen-bindings [--dump <path>] [--classes <A,B,…>]".to_owned()
}

fn gen_bindings(args: &[String]) -> Result<(), String> {
    let mut dump: Option<PathBuf> = None;
    let mut classes: Option<Vec<String>> = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let value = rest.next().ok_or_else(usage)?;
        match arg.as_str() {
            "--dump" => dump = Some(PathBuf::from(value)),
            "--classes" => classes = Some(value.split(',').map(str::to_owned).collect()),
            _ => return Err(usage()),
        }
    }
    let dump = match dump {
        Some(dump) => dump,
        None => std::env::var_os("MOONCAKE_API_DUMP")
            .map(PathBuf::from)
            .ok_or("no --dump given and $MOONCAKE_API_DUMP isn't set (run in `nix develop`)")?,
    };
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
        datatypes: read(&bindings_dir.join("datatypes.d.mc"))?,
        classes,
    };
    let output = bindings::generate(&input).map_err(|err| err.to_string())?;
    let out_path = bindings_dir.join("engine.d.mc");
    std::fs::write(&out_path, output).map_err(|err| format!("{}: {err}", out_path.display()))?;
    println!("wrote {}", out_path.display());
    Ok(())
}
