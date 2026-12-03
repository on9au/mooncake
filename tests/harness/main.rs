//! Snapshot and Luau-check harness over `tests/cases/**/*.mc` (DESIGN.md §7).
//!
//! For each case, the harness snapshots whatever the compiler produced (tokens, tree,
//! diagnostics, Luau) into `tests/snapshots`. It then checks any generated Luau with the dev
//! shell's Luau tools and compares its output with the case's `// expect-output:` lines.
//!
//! Cases under `tests/cases/engine/` are engine code and are checked with `luau-lsp` against the
//! Roblox definitions; every other case is plain Luau and is checked with `luau-analyze`.

mod case;
mod explanations;
mod luau;
mod project;

use std::collections::BTreeSet;
use std::fs;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};

use case::{Case, CaseKind};
use luau::{Outcome, Solver};
use mooncake_driver::{CompileError, Declarations, LowerOptions};
use mooncake_span::{ColorChoice, Diagnostic, Severity, SourceDb};
use mooncake_syntax::FileKind;

/// Everything the compiler produced for one case.
#[derive(Debug, Default)]
struct Outputs {
    /// `(kind, text)` pairs, such as `("tokens", …)`, each stored as its own snapshot.
    snapshots: Vec<(&'static str, String)>,
    luau: Option<String>,
    /// The code of every diagnostic, for the check that each registered code has a case.
    codes: Vec<String>,
    /// Whether some diagnostic is an error.
    has_errors: bool,
    /// Whether the case ran every phase, so it must compile unless it's an error case.
    whole_pipeline: bool,
    /// Why code generation stopped, if it met a feature it doesn't support yet.
    unsupported: Option<String>,
}

/// Runs the compiler over a case.
///
/// Cases under `lexer/` stop after lexing and snapshot their tokens, cases under `parser/` stop
/// after parsing and snapshot their tree, and cases under `resolve/` stop after name resolution
/// and snapshot their HIR. The rest run every phase with the prelude in scope and snapshot the
/// generated Luau. Every case gets a `diagnostics` snapshot, empty when the case is clean, so a
/// new error in a case that used to compile shows up as a diff.
fn compile(case: &Case, db: &mut SourceDb, decls: &Declarations) -> Outputs {
    let file = db
        .add(case.name(), case.source.as_str())
        .unwrap_or_else(|err| panic!("{err}"));
    let db = &*db;
    let render = |diagnostics: &[Diagnostic]| -> String {
        diagnostics
            .iter()
            .map(|d| d.render(db, ColorChoice::Never))
            .collect()
    };
    let codes = |diagnostics: &[Diagnostic]| -> Vec<String> {
        diagnostics
            .iter()
            .map(|d| d.code().as_str().to_owned())
            .collect()
    };

    if case.rel_path.starts_with("lexer") {
        let lexed = mooncake_syntax::lex(db, file);
        return Outputs {
            snapshots: vec![
                ("tokens", mooncake_syntax::dump_tokens(db, &lexed.tokens)),
                ("diagnostics", render(&lexed.diagnostics)),
            ],
            luau: None,
            codes: codes(&lexed.diagnostics),
            ..Outputs::default()
        };
    }

    if case.rel_path.starts_with("parser") {
        let parse = mooncake_syntax::parse(db, file, FileKind::from_file_name(&case.name()));
        return Outputs {
            snapshots: vec![
                ("ast", mooncake_syntax::dump_tree(&parse.syntax())),
                ("diagnostics", render(parse.diagnostics())),
            ],
            luau: None,
            codes: codes(parse.diagnostics()),
            ..Outputs::default()
        };
    }

    if case.rel_path.starts_with("resolve") {
        let resolved = mooncake_driver::resolve(db, decls, file);
        return Outputs {
            snapshots: vec![
                ("hir", mooncake_sema::dump_file(db, &resolved.hir, file)),
                ("diagnostics", render(&resolved.diagnostics)),
            ],
            luau: None,
            codes: codes(&resolved.diagnostics),
            ..Outputs::default()
        };
    }

    let compiled = mooncake_driver::compile(db, decls, file, LowerOptions::default());
    let diagnostics = &compiled.analysis.diagnostics;
    let mut outputs = Outputs {
        snapshots: vec![("diagnostics", render(diagnostics))],
        luau: None,
        codes: codes(diagnostics),
        has_errors: diagnostics.iter().any(|d| d.severity() == Severity::Error),
        whole_pipeline: true,
        unsupported: None,
    };
    match compiled.output {
        Ok(luau) => {
            outputs.snapshots.push(("luau", luau.code.clone()));
            outputs.luau = Some(luau.code);
        }
        Err(CompileError::Errors) => {}
        Err(CompileError::Unsupported(unsupported)) => {
            outputs.unsupported = Some(unsupported.to_string());
        }
    }
    outputs
}

#[test]
fn cases() {
    let root = tests_dir().join("cases");
    let cases = case::discover(&root)
        .unwrap_or_else(|err| panic!("cannot read cases under {}: {err}", root.display()));

    let mut failed_cases = 0;
    let mut report = String::new();
    let mut produced = BTreeSet::new();
    // One database for every case, so the declaration files are parsed and resolved once.
    let mut db = SourceDb::new();
    let decls = mooncake_driver::add_declarations(&mut db);
    for case in &cases {
        let outputs = compile(case, &mut db, &decls);
        produced.extend(outputs.codes.iter().cloned());
        let failures = check_case(case, &outputs);
        if !failures.is_empty() {
            failed_cases += 1;
        }
        for failure in failures {
            report.push_str(&format!("\n{}: {failure}\n", case.name()));
        }
    }
    let projects = project::discover(&root)
        .unwrap_or_else(|err| panic!("cannot read projects under {}: {err}", root.display()));
    for case in &projects {
        let outputs = project::run(case, &mut db, &decls, &|dir, name, text| {
            snapshot(dir, name, &case.dir, text)
        });
        produced.extend(outputs.codes);
        if !outputs.failures.is_empty() {
            failed_cases += 1;
        }
        for failure in outputs.failures {
            report.push_str(&format!("\n{}: {failure}\n", case.name()));
        }
    }
    assert!(
        failed_cases == 0,
        "{failed_cases} of {} cases failed:\n{report}",
        cases.len() + projects.len()
    );

    // Every registered code is produced by some case (DESIGN.md §13.5).
    let untested: Vec<_> = mooncake_driver::codes()
        .map(|doc| doc.code().as_str())
        .filter(|code| !produced.contains(*code))
        .collect();
    assert!(untested.is_empty(), "no case produces {untested:?}");
}

/// Returns one message per problem with the case's outputs.
fn check_case(case: &Case, outputs: &Outputs) -> Vec<String> {
    let mut failures = Vec::new();
    if let Some(unsupported) = &outputs.unsupported {
        failures.push(format!("code generation stopped: {unsupported}"));
    }
    if outputs.whole_pipeline {
        // DESIGN.md §7: error cases must produce errors, and every other case must compile.
        let is_error_case = case
            .rel_path
            .components()
            .any(|c| c.as_os_str() == "errors");
        if is_error_case && !outputs.has_errors {
            failures.push("is under `errors/` but produced no error".to_owned());
        }
        if !is_error_case && outputs.has_errors {
            failures.push("has errors but isn't under `errors/`".to_owned());
        }
    }
    for (kind, text) in &outputs.snapshots {
        if let Err(failure) = assert_snapshot(case, kind, text) {
            failures.push(failure);
        }
    }
    match &outputs.luau {
        Some(code) => failures.extend(check_luau(case, code)),
        None if case.expected_output.is_some() => {
            failures.push("has `// expect-output:` lines but produced no Luau".to_owned());
        }
        None => {}
    }
    failures
}

fn assert_snapshot(case: &Case, kind: &str, text: &str) -> Result<(), String> {
    let dir = case.rel_path.parent().unwrap_or(Path::new(""));
    let name = format!("{}.{kind}", case.stem());
    snapshot(dir, &name, &case.path, text)
        .map_err(|_| format!("`{kind}` snapshot does not match; run `cargo insta review`"))
}

/// Compares `text` with the snapshot `name` under `tests/snapshots/<dir>`.
fn snapshot(dir: &Path, name: &str, input: &Path, text: &str) -> Result<(), String> {
    let snapshot_dir = tests_dir().join("snapshots").join(dir);
    let mut settings = insta::Settings::clone_current();
    settings.set_snapshot_path(snapshot_dir);
    settings.set_prepend_module_to_snapshot(false);
    settings.set_input_file(input);
    // insta reports a mismatch by panicking. Catching it lets the other cases run, which is
    // what `insta::glob!` does too.
    panic::catch_unwind(AssertUnwindSafe(|| {
        settings.bind(|| insta::assert_snapshot!(name, text));
    }))
    .map_err(|_| format!("`{name}` snapshot does not match; run `cargo insta review`"))
}

fn check_luau(case: &Case, code: &str) -> Vec<String> {
    let file = scratch_file(&case.rel_path.with_extension("luau"), code);
    let mut failures = Vec::new();
    for solver in Solver::BOTH {
        let outcome = match case.kind {
            CaseKind::Pure => luau::analyze(&file, solver),
            CaseKind::Engine => luau::analyze_engine(&file, solver),
        };
        if let Outcome::Failed { output } = outcome {
            failures.push(format!("Luau check failed ({solver:?} solver):\n{output}"));
        }
    }

    let Some(expected) = &case.expected_output else {
        return failures;
    };
    if case.kind == CaseKind::Engine {
        failures.push("engine cases can't use `// expect-output:`; `luau` can't run them".into());
        return failures;
    }
    match luau::run(&file) {
        Outcome::Passed { stdout } if stdout == *expected => {}
        Outcome::Passed { stdout } => failures.push(format!(
            "output differs\n--- expected\n{expected}--- actual\n{stdout}"
        )),
        Outcome::Failed { output } => failures.push(format!("runtime error:\n{output}")),
        Outcome::Skipped => {}
    }
    failures
}

/// The repository's `tests` directory; the harness's package is the workspace root.
fn tests_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests")
}

/// Writes `contents` under Cargo's per-target temporary directory and returns the path.
fn scratch_file(rel_path: &Path, contents: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("harness")
        .join(rel_path);
    let dir = path.parent().expect("a scratch path has a parent");
    fs::create_dir_all(dir).unwrap_or_else(|err| panic!("cannot create {}: {err}", dir.display()));
    fs::write(&path, contents)
        .unwrap_or_else(|err| panic!("cannot write {}: {err}", path.display()));
    path
}

/// Self-tests: the tools are wired up, so a check that passes means something.
mod tools {
    use super::*;

    fn assert_passes(outcome: Outcome) {
        assert!(
            matches!(outcome, Outcome::Passed { .. } | Outcome::Skipped),
            "{outcome:?}"
        );
    }

    fn assert_fails_with(outcome: Outcome, needle: &str) {
        match outcome {
            Outcome::Failed { output } => assert!(output.contains(needle), "{output}"),
            Outcome::Skipped => {}
            Outcome::Passed { .. } => panic!("expected a failure mentioning {needle:?}"),
        }
    }

    #[test]
    fn luau_analyze_checks_strict_mode_under_both_solvers() {
        let good = scratch_file(
            Path::new("self-test/pure_ok.luau"),
            "--!strict\nlocal x: number = 1\nprint(x + 1)\n",
        );
        let bad = scratch_file(
            Path::new("self-test/pure_bad.luau"),
            "--!strict\nlocal x: number = \"one\"\nprint(x)\n",
        );
        for solver in Solver::BOTH {
            assert_passes(luau::analyze(&good, solver));
            assert_fails_with(luau::analyze(&bad, solver), "TypeError");
        }
    }

    #[test]
    fn luau_lsp_checks_engine_code_under_both_solvers() {
        let good = scratch_file(
            Path::new("self-test/engine_ok.luau"),
            "--!strict\nlocal part: Part = Instance.new(\"Part\")\npart.Anchored = true\n\
             print(game:GetService(\"Players\").MaxPlayers)\n",
        );
        // Only the Roblox definitions know that `Instance.new("Model")` isn't a `Part`.
        let bad = scratch_file(
            Path::new("self-test/engine_bad.luau"),
            "--!strict\nlocal part: Part = Instance.new(\"Model\")\nprint(part)\n",
        );
        for solver in Solver::BOTH {
            assert_passes(luau::analyze_engine(&good, solver));
            assert_fails_with(luau::analyze_engine(&bad, solver), "'Part'");
        }
    }

    #[test]
    fn luau_runs_code_and_reports_runtime_errors() {
        let good = scratch_file(
            Path::new("self-test/run_ok.luau"),
            "print(\"hello\")\nprint(1 + 2)\n",
        );
        let bad = scratch_file(Path::new("self-test/run_bad.luau"), "error(\"boom\")\n");
        match luau::run(&good) {
            Outcome::Passed { stdout } => assert_eq!(stdout, "hello\n3\n"),
            Outcome::Skipped => {}
            Outcome::Failed { output } => panic!("{output}"),
        }
        assert_fails_with(luau::run(&bad), "boom");
    }
}
