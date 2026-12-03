//! Runs the dev shell's Luau tools over generated code.
//!
//! A tool that isn't installed, or a missing `$MOONCAKE_ROBLOX_DEFS`, skips the check with a
//! notice instead of failing it, so the suite still runs outside `nix develop`.

use std::collections::BTreeSet;
use std::env;
use std::ffi::OsString;
use std::io::{self, ErrorKind, Write};
use std::path::Path;
use std::process::Command;
use std::sync::Mutex;

/// Environment variable holding luau-lsp's Roblox type definitions, set by the dev shell.
const ROBLOX_DEFS_VAR: &str = "MOONCAKE_ROBLOX_DEFS";

/// Which Luau type solver a check runs under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Solver {
    New,
    Old,
}

impl Solver {
    /// Generated code must pass under both.
    pub(crate) const BOTH: [Self; 2] = [Self::New, Self::Old];
}

/// The result of running one tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// The tool exited successfully.
    Passed { stdout: String },
    /// The tool reported a problem; `output` holds everything it printed.
    Failed { output: String },
    /// The tool or its data isn't available, and a notice was printed.
    Skipped,
}

/// Type-checks plain Luau with `luau-analyze --mode=strict`.
pub(crate) fn analyze(file: &Path, solver: Solver) -> Outcome {
    let solver = match solver {
        Solver::New => "--solver=new",
        Solver::Old => "--solver=old",
    };
    exec(
        "luau-analyze",
        [OsString::from("--mode=strict"), solver.into(), file.into()],
    )
}

/// Type-checks engine code with `luau-lsp analyze` against the pinned Roblox definitions.
pub(crate) fn analyze_engine(file: &Path, solver: Solver) -> Outcome {
    let Some(defs) = env::var_os(ROBLOX_DEFS_VAR) else {
        skip_notice(&format!("${ROBLOX_DEFS_VAR} is not set"));
        return Outcome::Skipped;
    };
    let mut definitions = OsString::from("--definitions=@roblox=");
    definitions.push(defs);
    let solver = match solver {
        Solver::New => "--flag:LuauSolverV2=true",
        Solver::Old => "--flag:LuauSolverV2=false",
    };
    // luau-lsp reads flags only when they come before the file.
    exec(
        "luau-lsp",
        [
            OsString::from("analyze"),
            "--platform=roblox".into(),
            definitions,
            solver.into(),
            file.into(),
        ],
    )
}

/// Type-checks one file of a project with `luau-lsp analyze`, which resolves its requires through
/// the Rojo-style `sourcemap`.
pub(crate) fn analyze_project(file: &Path, sourcemap: &Path, solver: Solver) -> Outcome {
    let Some(defs) = env::var_os(ROBLOX_DEFS_VAR) else {
        skip_notice(&format!("${ROBLOX_DEFS_VAR} is not set"));
        return Outcome::Skipped;
    };
    let mut definitions = OsString::from("--definitions=@roblox=");
    definitions.push(defs);
    let mut sourcemap_arg = OsString::from("--sourcemap=");
    sourcemap_arg.push(sourcemap);
    let solver = match solver {
        Solver::New => "--flag:LuauSolverV2=true",
        Solver::Old => "--flag:LuauSolverV2=false",
    };
    exec(
        "luau-lsp",
        [
            OsString::from("analyze"),
            "--platform=roblox".into(),
            definitions,
            sourcemap_arg,
            solver.into(),
            file.into(),
        ],
    )
}

/// Runs plain Luau with `luau`.
pub(crate) fn run(file: &Path) -> Outcome {
    exec("luau", [file])
}

fn exec<I, S>(tool: &str, args: I) -> Outcome
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    match Command::new(tool).args(args).output() {
        Err(err) if err.kind() == ErrorKind::NotFound => {
            skip_notice(&format!("{tool} is not on PATH"));
            Outcome::Skipped
        }
        Err(err) => Outcome::Failed {
            output: format!("could not run {tool}: {err}"),
        },
        Ok(out) if out.status.success() => Outcome::Passed {
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        },
        Ok(out) => Outcome::Failed {
            output: format!(
                "{tool} exited with {}\n{}{}",
                out.status,
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        },
    }
}

/// Prints each distinct skip reason once per test run.
///
/// It writes to stderr directly, because libtest captures `eprintln!` output from passing tests.
fn skip_notice(reason: &str) {
    static SHOWN: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    let first_time = SHOWN
        .lock()
        .expect("skip notice lock poisoned")
        .insert(reason.to_owned());
    if first_time {
        // A notice that can't be written isn't worth failing the suite over.
        let _ = writeln!(io::stderr(), "note: skipping Luau checks: {reason}");
    }
}
