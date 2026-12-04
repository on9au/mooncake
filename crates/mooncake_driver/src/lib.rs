//! Runs the compiler pipeline and collects outputs and diagnostics.
//!
//! [`analyze`] lexes, parses, resolves and type-checks one file, [`compile`] also generates its
//! Luau, and [`build`] compiles a whole project.

mod build;
mod layout;
mod manifest;
mod project;

pub use mooncake_sema::Context;
use mooncake_sema::{Hir, SourceInput, Typeck};
use mooncake_span::{CodeDoc, Diagnostic, FileId, Severity, SourceDb};
use mooncake_syntax::{FileKind, Parse};
use std::path::Path;
use thiserror::Error;

pub use build::{BuildError, BuildOptions, BuildReport, build};
pub use layout::{Layout, LayoutError, ROJO_PROJECT_NAME};
pub use manifest::{Build, Contexts, MANIFEST_NAME, Manifest, Package, Project, ProjectError};
pub use mooncake_luau::{LowerOptions, LuauFile, SourceMap, Unsupported};
pub use mooncake_sema::hir::{Location, SUPPORT_ROOT};
pub use project::{ProjectFile, SourcePaths};

/// The prelude's file name in a [`SourceDb`], as diagnostics show it.
pub const PRELUDE_NAME: &str = "prelude.d.mc";

/// The prelude's source (DESIGN.md §5), built into the compiler.
pub const PRELUDE: &str = include_str!("../../../bindings/prelude.d.mc");

/// Every diagnostic code the compiler can report, with its explanation, across all phases.
pub fn codes() -> impl Iterator<Item = &'static CodeDoc> {
    mooncake_syntax::CODES.iter().chain(mooncake_sema::CODES)
}

/// Looks up a code's explanation for `mooncake explain`. The case of `code` doesn't matter.
pub fn explain(code: &str) -> Option<&'static CodeDoc> {
    codes().find(|doc| doc.code().as_str().eq_ignore_ascii_case(code))
}

/// The declaration files built into the compiler, by the names diagnostics show: the prelude
/// (DESIGN.md §5), the generated engine bindings and the hand-written Roblox libraries.
pub const DECLARATIONS: [(&str, &str); 3] = [
    (PRELUDE_NAME, PRELUDE),
    ("engine.d.mc", include_str!("../../../bindings/engine.d.mc")),
    (
        "libraries.d.mc",
        include_str!("../../../bindings/libraries.d.mc"),
    ),
];

/// The compiler's own modules (DESIGN.md §3.9), by the last segment of their module path,
/// `mooncake.datastore`: the errors of the engine members that throw.
pub const SUPPORT: [(&str, &str); 3] = [
    (
        "datastore",
        include_str!("../../../bindings/support/datastore.mc"),
    ),
    ("http", include_str!("../../../bindings/support/http.mc")),
    (
        "service",
        include_str!("../../../bindings/support/service.mc"),
    ),
];

/// The runtime of scopes (DESIGN.md §3.14), written in Luau: the module's name, the declaration file
/// standing for it, and its Luau, which is copied into a project that uses scopes.
pub const RUNTIME: (&str, &str, &str) = (
    "Scope",
    include_str!("../../../bindings/support/Scope.d.mc"),
    include_str!("../../../bindings/support/Scope.luau"),
);

/// Declaration files added to a [`SourceDb`], parsed and resolved once, to be shared by every
/// file compiled against them, and the compiler's own modules, analyzed with every project.
#[derive(Debug, Clone)]
pub struct Declarations {
    parses: Vec<Parse>,
    resolved: mooncake_sema::ResolvedDeclarations,
    /// The compiler's own modules with their names, such as `datastore`.
    support: Vec<(FileId, &'static str)>,
    /// The declaration file standing for the runtime of scopes.
    runtime: Option<FileId>,
}

impl Declarations {
    /// Parses and resolves declaration files already in `db`.
    ///
    /// # Panics
    ///
    /// Panics if a file came from a different database.
    pub fn new(db: &SourceDb, files: &[FileId]) -> Self {
        let parses: Vec<Parse> = files
            .iter()
            .map(|&id| mooncake_syntax::parse(db, id, FileKind::Declaration))
            .collect();
        let resolved = mooncake_sema::resolve_declarations(db, &parses);
        Self {
            parses,
            resolved,
            support: Vec::new(),
            runtime: None,
        }
    }

    /// The compiler's own modules as project files, placed under `support_dir` (the output
    /// directory their Luau goes in) when the layout places it.
    pub fn support_files(&self, layout: Option<(&Layout, &Path)>) -> Vec<ProjectFile> {
        self.support
            .iter()
            .map(|&(file, name)| ProjectFile {
                file,
                module: Some(vec![SUPPORT_ROOT.to_owned(), name.to_owned()]),
                context: Some(Context::Shared),
                location: layout
                    .and_then(|(layout, dir)| layout.location(&dir.join(format!("{name}.luau")))),
                luau_beside: Some(file) == self.runtime,
                support: true,
            })
            .collect()
    }

    /// The compiler's own modules where `rojo init`'s layout puts them, `mooncake` in
    /// `ReplicatedStorage.Shared`: for a file analyzed without a project, so its Luau can still
    /// be generated.
    pub fn default_support_files(&self) -> Vec<ProjectFile> {
        let mut files = self.support_files(None);
        for file in &mut files {
            let name = self.support_name(file.file).unwrap_or_default();
            file.location = Some(Location {
                path: ["ReplicatedStorage", "Shared", SUPPORT_ROOT, name]
                    .map(str::to_owned)
                    .to_vec(),
                tree: None,
            });
        }
        files
    }

    /// The Luau of one of the compiler's own modules that's written by hand: the runtime.
    pub fn support_luau(&self, file: FileId) -> Option<&'static str> {
        (Some(file) == self.runtime).then_some(RUNTIME.2)
    }

    /// The name of one of the compiler's own modules, such as `datastore`.
    pub fn support_name(&self, file: FileId) -> Option<&'static str> {
        self.support
            .iter()
            .find(|&&(id, _)| id == file)
            .map(|&(_, name)| name)
    }

    /// Whether `file` is one of the declaration files.
    pub fn contains(&self, file: FileId) -> bool {
        self.parses.iter().any(|parse| parse.file() == file)
    }

    /// The parse of one of the declaration files.
    pub fn parse(&self, file: FileId) -> Option<&Parse> {
        self.parses.iter().find(|parse| parse.file() == file)
    }
}

/// Adds the built-in declaration files to `db`, then parses and resolves them, and adds the
/// compiler's own modules.
pub fn add_declarations(db: &mut SourceDb) -> Declarations {
    let files: Vec<FileId> = DECLARATIONS
        .iter()
        .map(|&(name, text)| {
            db.add(name, text)
                .expect("the declaration files are far smaller than the file size limit")
        })
        .collect();
    let mut declarations = Declarations::new(db, &files);
    declarations.support = SUPPORT
        .iter()
        .map(|&(name, text)| {
            let file = db
                .add(format!("{SUPPORT_ROOT}/{name}.mc"), text)
                .expect("the compiler's modules are far smaller than the file size limit");
            (file, name)
        })
        .collect();
    let (name, decl, _) = RUNTIME;
    let runtime = db
        .add(format!("{SUPPORT_ROOT}/{name}.d.mc"), decl)
        .expect("the runtime's declaration file is far smaller than the file size limit");
    declarations.support.push((runtime, name));
    declarations.runtime = Some(runtime);
    declarations
}

/// The result of running every phase that exists over one file.
#[derive(Debug)]
pub struct Analysis {
    /// The resolved program: the file plus the declaration files it was given.
    pub hir: Hir,
    /// The types of every body.
    pub typeck: Typeck,
    /// Every diagnostic, the declaration files' included, ordered by file and position.
    pub diagnostics: Vec<Diagnostic>,
}

/// Parses and resolves `file`, with `declarations` (such as those from [`add_declarations`])
/// in scope, and stops before type checking.
///
/// Each file's grammar follows its name: `.d.mc` files are declaration files. The diagnostics
/// are ordered by file and position.
///
/// # Panics
///
/// Panics if a file came from a different database.
pub fn resolve(
    db: &SourceDb,
    declarations: &Declarations,
    file: FileId,
) -> mooncake_sema::Resolved {
    resolve_project(db, declarations, &[ProjectFile::standalone(file)])
}

/// Parses and resolves the files of a project together, so they can import each other
/// (§3.13), and stops before type checking.
///
/// # Panics
///
/// Panics if a file came from a different database.
pub fn resolve_project(
    db: &SourceDb,
    declarations: &Declarations,
    files: &[ProjectFile],
) -> mooncake_sema::Resolved {
    // The compiler's own modules, where `rojo init` would put them, unless the project placed them.
    let support = if files.iter().any(|file| file.support) {
        Vec::new()
    } else {
        declarations.default_support_files()
    };
    let inputs: Vec<SourceInput> = files
        .iter()
        .chain(&support)
        .map(|file| SourceInput {
            parse: mooncake_syntax::parse(
                db,
                file.file,
                FileKind::from_file_name(db.name(file.file)),
            ),
            module: file.module.clone(),
            context: file.context,
            location: file.location.clone(),
            luau_beside: file.luau_beside,
            support: file.support,
        })
        .collect();
    let mut diagnostics: Vec<Diagnostic> = declarations
        .parses
        .iter()
        .chain(inputs.iter().map(|input| &input.parse))
        .flat_map(|parse| parse.diagnostics().iter().cloned())
        .collect();
    let resolved = mooncake_sema::resolve(db, &declarations.resolved, &inputs);
    diagnostics.extend(resolved.diagnostics);
    sort(&mut diagnostics);
    mooncake_sema::Resolved {
        hir: resolved.hir,
        diagnostics,
    }
}

/// Runs every phase up to type checking over `file`, with `declarations` (such as those
/// from [`add_declarations`]) in scope.
///
/// # Panics
///
/// Panics if a file came from a different database.
pub fn analyze(db: &SourceDb, declarations: &Declarations, file: FileId) -> Analysis {
    analyze_in(db, declarations, file, None)
}

/// Like [`analyze`], for a module file that `mooncake.toml` maps to `context` (§3.10). Scripts
/// take their context from their name, and unmapped modules are shared.
///
/// # Panics
///
/// Panics if a file came from a different database.
pub fn analyze_in(
    db: &SourceDb,
    declarations: &Declarations,
    file: FileId,
    context: Option<Context>,
) -> Analysis {
    let mut input = ProjectFile::standalone(file);
    input.context = context;
    analyze_project(db, declarations, &[input])
}

/// Runs every phase up to type checking over the files of a project together.
///
/// # Panics
///
/// Panics if a file came from a different database.
pub fn analyze_project(
    db: &SourceDb,
    declarations: &Declarations,
    files: &[ProjectFile],
) -> Analysis {
    let resolved = resolve_project(db, declarations, files);
    let mut diagnostics = resolved.diagnostics;
    let contexts: Vec<(FileId, Context)> = files
        .iter()
        .filter_map(|file| Some((file.file, file.context?)))
        .collect();
    let checked = mooncake_sema::check(&resolved.hir, &contexts);
    diagnostics.extend(checked.diagnostics);
    sort(&mut diagnostics);
    Analysis {
        hir: resolved.hir,
        typeck: checked.typeck,
        diagnostics,
    }
}

fn sort(diagnostics: &mut [Diagnostic]) {
    diagnostics.sort_by_key(|d| (d.span().file(), d.span().start(), d.span().end()));
}

/// One file run through every phase.
#[derive(Debug)]
pub struct Compilation {
    /// The analysis, with every diagnostic.
    pub analysis: Analysis,
    /// The generated Luau, or why there is none.
    pub output: Result<LuauFile, CompileError>,
}

/// Why a file produced no Luau.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CompileError {
    /// The diagnostics include an error.
    #[error("the file has errors")]
    Errors,
    /// The file uses a feature code generation doesn't support yet.
    #[error(transparent)]
    Unsupported(#[from] Unsupported),
}

/// Runs every phase over `file`, generating Luau when there are no errors.
///
/// # Panics
///
/// Panics if a file came from a different database.
pub fn compile(
    db: &SourceDb,
    declarations: &Declarations,
    file: FileId,
    options: LowerOptions,
) -> Compilation {
    compile_in(db, declarations, file, None, options)
}

/// Like [`compile`], for a module file that `mooncake.toml` maps to `context`.
///
/// # Panics
///
/// Panics if a file came from a different database.
pub fn compile_in(
    db: &SourceDb,
    declarations: &Declarations,
    file: FileId,
    context: Option<Context>,
    options: LowerOptions,
) -> Compilation {
    let analysis = analyze_in(db, declarations, file, context);
    let output = lower(db, &analysis, file, options);
    Compilation { analysis, output }
}

/// Generates the Luau of one file of an analysis. A file with errors produces none, and neither
/// does one that imports a module with errors, directly or not.
///
/// # Panics
///
/// Panics if `file` isn't one of the analysis's files.
pub fn lower(
    db: &SourceDb,
    analysis: &Analysis,
    file: FileId,
    options: LowerOptions,
) -> Result<LuauFile, CompileError> {
    let mut seen = vec![file];
    let mut index = 0;
    while let Some(&current) = seen.get(index) {
        let imported = analysis
            .hir
            .files()
            .iter()
            .filter(|f| f.file == current)
            .flat_map(|f| f.imports.iter().map(|import| import.module));
        for module in imported {
            if !seen.contains(&module) {
                seen.push(module);
            }
        }
        index += 1;
    }
    let has_errors = analysis
        .diagnostics
        .iter()
        .any(|d| d.severity() == Severity::Error && seen.contains(&d.span().file()));
    if has_errors {
        return Err(CompileError::Errors);
    }
    mooncake_luau::lower(db, &analysis.hir, &analysis.typeck, file, options)
        .map_err(CompileError::from)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn codes_are_unique() {
        let mut seen = HashSet::new();
        for doc in codes() {
            assert!(
                seen.insert(doc.code()),
                "{} is registered twice",
                doc.code()
            );
        }
    }

    #[test]
    fn every_explanation_has_a_title() {
        for doc in codes() {
            assert!(
                !doc.title().is_empty(),
                "{} doesn't start with `# Title`",
                doc.code()
            );
        }
    }

    #[test]
    fn explain_ignores_case() {
        let doc = explain("e0006").expect("E0006 is registered");
        assert_eq!(doc.code().as_str(), "E0006");
        assert!(explain("E9999").is_none());
    }

    /// Arbitrary input must never make a phase panic. Fragments that exercise names, scopes and
    /// class headers are glued in random orders; a fixed-seed xorshift generator keeps the test
    /// deterministic. `MOONCAKE_FUZZ_ROUNDS` sets the number of rounds, and with
    /// `MOONCAKE_FUZZ_DEBUG` set each input is printed, so the last one before a failure is the
    /// culprit.
    #[test]
    fn arbitrary_input_never_panics() {
        let fragments = [
            "fn",
            "class",
            "interface",
            "impl",
            "for",
            "pub",
            "open",
            "abstract",
            "sealed",
            "final",
            "extern",
            "namespace",
            "let",
            "mut",
            "init",
            "self",
            "super",
            "if",
            "else",
            "when",
            "is",
            "specialize",
            "await",
            "while",
            "in",
            "return",
            "break",
            "continue",
            "nil",
            "true",
            "static",
            "constructor",
            "operator",
            "x",
            "y",
            "Foo",
            "Bar",
            "print",
            "math",
            "Int",
            "Array",
            "Unknown",
            "__x",
            "1",
            "2.5",
            "\"s ${x} $y\"",
            "{",
            "}",
            "(",
            ")",
            "[",
            "]",
            "<",
            ">",
            ",",
            ";",
            ":",
            "::",
            ".",
            "?.",
            "?:",
            "?",
            "->",
            "=>",
            "..",
            "@",
            "!",
            "=",
            "==",
            "+",
            "+=",
            "&&",
            "|",
            "||",
            "yields",
            "fn",
            "..T",
            "'q'",
            "/* c */",
            "\n",
            "import",
            "shared",
            "a",
            "b",
            "server",
            "shared.a",
            "shared.b.Foo",
            "@require(\"ReplicatedStorage.P\")",
        ];
        let rounds = std::env::var("MOONCAKE_FUZZ_ROUNDS")
            .ok()
            .and_then(|rounds| rounds.parse().ok())
            .unwrap_or(2_000u32);
        let mut state: u64 = 0x2545_F491_4F6C_DD1D;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut db = SourceDb::new();
        let decls = add_declarations(&mut db);
        // Every other round is a project of three files that may import each other.
        let project = Project {
            root: std::path::PathBuf::new(),
            manifest: Manifest::default(),
            manifest_path: None,
        };
        let layout = Layout::rojo_init(std::path::Path::new("out"));
        let project_names = [
            [
                "src/shared/a.mc",
                "src/shared/b.mc",
                "src/server/c.server.mc",
            ],
            [
                "src/shared/a.mc",
                "src/shared/b.d.mc",
                "src/client/c.client.mc",
            ],
        ];
        for round in 0..rounds {
            let names: &[&str] = if round % 2 == 1 {
                &project_names[(round as usize / 2) % 2]
            } else {
                &[["a.mc", "a.server.mc", "a.d.mc"][(round as usize / 2) % 3]]
            };
            let mut files = Vec::new();
            for &name in names {
                let len = (next() % 60) as usize;
                let mut text = String::new();
                for _ in 0..len {
                    text.push_str(fragments[(next() % fragments.len() as u64) as usize]);
                    text.push(' ');
                }
                if std::env::var_os("MOONCAKE_FUZZ_DEBUG").is_some() {
                    eprintln!("{name} {text:?}");
                }
                let file = db.add(name, text).unwrap();
                files.push(if names.len() == 1 {
                    ProjectFile::standalone(file)
                } else {
                    project.project_file(&layout, file, std::path::Path::new(name))
                });
            }
            let analysis = analyze_project(&db, &decls, &files);
            for diagnostic in &analysis.diagnostics {
                diagnostic.render(&db, mooncake_span::ColorChoice::Never);
            }
            for input in &files {
                let _ = lower(&db, &analysis, input.file, LowerOptions::default());
                mooncake_sema::dump_file(&db, &analysis.hir, input.file);
            }
        }
    }

    /// Programs made of well-formed statements in random orders mostly type-check, so they
    /// exercise lowering: it must not panic, and every program that checks must lower, because
    /// the statements only use features code generation supports.
    #[test]
    fn checked_programs_always_lower() {
        let header = "fn f(x: Int) -> Int { if x > 0 { return x; } g(x) }\n\
                      fn g(x: Int) -> Int { when { x < -5 => panic(\"low\"), else => x - 1 } }\n\
                      let a = 1;\nlet mut b = 2;\nlet c = 3;\n\
                      let xs: MutArray<Int> = [1, 2];\nlet m: MutMap<String, Int> = MutMap();\n\
                      let w: Int? = nil;\nlet y = xs.indexOf(1);\nlet z = \"a\".find(\"a\");\n\
                      let mut ns: String? = nil;\nlet mut nm: Int? = w;\n\
                      open class Cell(pub let v: Int) { pub let mut n: Int = v; }\n\
                      impl Cell { open fn get(self) -> Int { self.n } fn bump(self) { self.n += 1; } }\n\
                      class Sub(v: Int) : Cell(v * 2) { init { self.bump(); } }\n\
                      impl Cell for Sub { fn get(self) -> Int { super.get() + 1 } }\n\
                      sealed class Sh { pub let mut k: Int = 0; }\n\
                      impl Sh { pub abstract fn area(self) -> Int; pub open fn d(self) -> Int { 1 } }\n\
                      class Ci(pub let r: Int) : Sh();\n\
                      impl Sh for Ci { fn area(self) -> Int { self.r } fn d(self) -> Int { super.d() + 1 } }\n\
                      sealed class Po : Sh();\n\
                      class Sq(pub let s: Int) : Po();\n\
                      impl Sh for Sq { fn area(self) -> Int { self.s * self.s } }\n\
                      let mut sh: Sh? = Ci(2);\nlet t: Sh = Sq(3);\n\
                      let LIMIT = [10, 20];\nfn lim() -> Int { LIMIT[0] ?: 0 }\nlet pt2 = Part();\n\
                      class Tm;\nimpl Destroyable for Tm { fn destroy(self) { print(1); } }\n\
                      scoped(until: p) class Rd(p: Part) { let tm: Tm = own Tm(); }\n";
        let fragments = [
            "let a = 1;",
            "b += a;",
            "print(a, b);",
            "if a > 0 { print(a); } else { b = 3; }",
            "for i in 0..3 { print(i); }",
            "xs.push(a);",
            "xs[0] = b;",
            "m[\"k\"] = a;",
            "let s = \"v${a} $b\";",
            "while b < 5 { b += 1; if b == 4 { break; } }",
            "let c = when a { 1 => 2, 3, 4 => { let t = a; t }, else => 5 };",
            "print(f(a));",
            "let d = { let e = a; e * 2 };",
            "let q = a > 0 && { b += 1; true };",
            "for (k, v) in m { print(k, v); }",
            "for (i, x) in xs.enumerate() { print(i, x, xs[i]); }",
            "let y = xs.indexOf(2);",
            "let z = \"ab\".find(\"b\");",
            "print(xs.last(), xs.removeAt(b), m.keys().len());",
            "let w: Int? = if b > 2 { nil } else { b };",
            "print(\"${w} ${y} ${z}\");",
            "{ let a = 5; print(a); }",
            "let n = (a + b) * -c / 2;",
            "let end = a.div(2) + 7.5.floor();",
            "if ns != nil { print(ns.len()); }",
            "if ns == nil { ns = \"v\"; } print(ns.len());",
            "ns = z?.rep(2);",
            "let q = ns?.upper() ?: \"none\";",
            "let r = nm ?: { let t = 4; t };",
            "if nm != nil && nm > 1 { b += nm; }",
            "while nm == nil { nm = 3; } b += nm;",
            "let o = when ns { nil => 0, \"v\" => 1, else => ns.len() };",
            "nm = if b > 2 { nil } else { b };",
            "for i in 0..2 { if nm == nil { continue; } b += nm; }",
            "if sh is Ci { print(sh.r); }",
            "let u = when sh { nil => 0, is Ci => sh.r, is Sq => sh.s };",
            "when t { is Po => print(t.area()), is Ci => { b += t.r; } }",
            "sh = if b > 2 { nil } else { t };",
            "if t !is Ci { b += t.d(); }",
            "let v = when t { is Ci, is Sq => 1 };",
            "// FAST PATH: squares are common.\nlet p = specialize t { is Sq => t.s, else => t.area() };",
            "t.k = sh?.area() ?: 0;",
            "while sh is Ci { sh = nil; }",
            "let o = when sh { !is Sq => 1, else => 2 } + (if sh is Po { sh.k } else { 0 });",
            "let pt = Part(); pt.Anchored = true; pt.Parent = workspace;",
            "for bp in workspace.childrenOf::<BasePart>() { bp.Transparency = 0.5; }",
            "let hp = workspace.findChild::<Part>(\"x\"); if hp != nil { print(hp.Name); }",
            "await task.wait(0.1);",
            "let vv = Vector3(1, 2, 3) + Vector3.one * 2; print(vv.Magnitude, -vv);",
            "for pl in Players.GetPlayers() { print(pl.Name, pl.Character?.Name ?: \"none\"); }",
            "let ins = workspace.FindFirstChild(\"a\"); if ins is Model { print(ins.Name); }",
            "let mt = when Enum.Material.Neon { Enum.Material.Neon => 1, else => 2 };",
            "let ds = workspace.descendantsOf::<Part>(); print(ds.len());",
            "let fc = await workspace.waitForChild::<Model>(\"m\"); print(fc.firstChildOf::<Part>());",
            "nm!!; b += nm;",
            "print(ns!!.len(), xs.first()!! + lim());",
            "let cf = CFrame(Vector3(a, b, 0)) * CFrame.Angles(0, 1, 0); print(cf.Position);",
            "let bc = BrickColor(\"Bright red\"); let bn = BrickColor(a); print(bc.Name, bn.Number);",
            "print(Roblox.Vector3.zero, Roblox.workspace.Name, Roblox.Enum.Material.Neon);",
            "let f = |x: Int| x + b; b += f(a);",
            "let g: fn(Int) -> Int = |x| { if x > 1 { return x; } x * 2 }; print(g(b));",
            "xs.forEach(|x| { b += x; });",
            "print(xs.map(|x| x * b).len(), xs.filter(|x| x > a).len(), xs.any(|x| x == b));",
            "let s = xs.fold(0, |acc, x| acc + x) + (xs.find(|x| x > 1) ?: 0);",
            "let h = || nm; if nm != nil { print(h()); }",
            "let k = |x: Int| -> Int { b }; nm = if b > 1 { k(1) } else { nil };",
            "pt2.Touched.Connect(|hit| { print(hit.Name); await task.wait(1); });",
            "Players.PlayerAdded.Connect(|pl| print(pl.Name)); task.delay(1, || print(b));",
            "let w = [lim].map(|q| q()); print(w.len());",
            "scope { let st = own Tm(); defer { print(b); } b += 1; }",
            "for i in 0..3 { scope { own Tm(); if i == 1 { continue; } if i == 2 { break; } } }",
            "scope(until: workspace) { on pt2.Touched |h| { print(h.Name); } }",
            "on Players.PlayerAdded |pl| { scope(until: pl) { defer { print(pl.Name); } } }",
            "let sc = Scope(); sc.add(Tm()); sc.add(|| print(a)); sc.destroy();",
            "let rd = Rd(Part()); let dz: Destroyable = rd; dz.destroy();",
            "scope { if nm == nil { b += 1; } else { b += nm; } own Scope.until(workspace); }",
        ];
        let rounds = std::env::var("MOONCAKE_FUZZ_ROUNDS")
            .ok()
            .and_then(|rounds| rounds.parse().ok())
            .unwrap_or(2_000u32);
        let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut lowered = 0;
        let mut db = SourceDb::new();
        let decls = add_declarations(&mut db);
        for _ in 0..rounds {
            let len = 1 + (next() % 14) as usize;
            let text: String = (0..len)
                .map(|_| fragments[(next() % fragments.len() as u64) as usize])
                .collect::<Vec<_>>()
                .join("\n");
            let text = format!("{header}{text}");
            if std::env::var_os("MOONCAKE_FUZZ_DEBUG").is_some() {
                eprintln!("{text:?}");
            }
            let file = db.add("a.server.mc", text.clone()).unwrap();
            let compiled = compile(&db, &decls, file, LowerOptions::default());
            match compiled.output {
                Ok(_) => lowered += 1,
                Err(CompileError::Errors) => {}
                Err(CompileError::Unsupported(unsupported)) => {
                    panic!("{unsupported} in:\n{text}")
                }
            }
        }
        assert!(
            lowered > rounds / 2,
            "only {lowered} of {rounds} programs checked"
        );
    }

    /// Every method the prelude declares on a built-in type has a lowering.
    #[test]
    fn every_builtin_method_has_a_lowering() {
        let mut db = SourceDb::new();
        let decls = add_declarations(&mut db);
        let file = db.add("empty.mc", "").unwrap();
        let analysis = analyze(&db, &decls, file);
        let hir = &analysis.hir;
        let lang = hir.lang;
        let classes = [
            lang.number,
            lang.int,
            lang.string,
            lang.array,
            lang.mut_array,
            lang.map,
            lang.mut_map,
            lang.scope,
        ];
        for class in classes.into_iter().flatten() {
            let mooncake_sema::hir::DefKind::Class(c) = &hir.def(class).kind else {
                panic!("{} isn't a class", hir.path(class));
            };
            for &member in &c.members {
                let member = hir.def(member);
                if matches!(&member.kind, mooncake_sema::hir::DefKind::Fn(f) if !f.is_static) {
                    assert!(
                        mooncake_sema::Builtin::lookup(&lang, class, &member.name).is_some(),
                        "`{}.{}` has no lowering",
                        hir.path(class),
                        member.name
                    );
                }
            }
        }
    }

    #[test]
    fn the_prelude_is_clean_and_declares_the_lang_items() {
        let mut db = SourceDb::new();
        let decls = add_declarations(&mut db);
        let file = db.add("empty.mc", "").unwrap();
        let analysis = analyze(&db, &decls, file);
        let rendered: Vec<String> = analysis
            .diagnostics
            .iter()
            .map(|d| d.render(&db, mooncake_span::ColorChoice::Never))
            .collect();
        assert!(rendered.is_empty(), "{}", rendered.join("\n"));
        let lang = analysis.hir.lang;
        for (name, def) in [
            ("Int", lang.int),
            ("Number", lang.number),
            ("String", lang.string),
            ("Bool", lang.bool),
            ("Unit", lang.unit),
            ("Never", lang.never),
            ("Unknown", lang.unknown),
            ("Array", lang.array),
            ("MutArray", lang.mut_array),
            ("Map", lang.map),
            ("MutMap", lang.mut_map),
            ("panic", lang.panic),
        ] {
            assert!(def.is_some(), "the prelude doesn't declare `{name}`");
        }
    }

    /// Compiling a file skips checks on the declaration files resolved ahead of time, so they're
    /// checked here as an ordinary program.
    #[test]
    fn the_declaration_files_check_cleanly() {
        let mut db = SourceDb::new();
        let parses: Vec<Parse> = DECLARATIONS
            .iter()
            .map(|&(name, text)| {
                let file = db.add(name, text).unwrap();
                mooncake_syntax::parse(&db, file, FileKind::Declaration)
            })
            .collect();
        let inputs: Vec<SourceInput> = parses.iter().cloned().map(SourceInput::new).collect();
        let resolved = mooncake_sema::resolve(&db, &Default::default(), &inputs);
        let checked = mooncake_sema::check(&resolved.hir, &[]);
        let rendered: Vec<String> = parses
            .iter()
            .flat_map(|parse| parse.diagnostics().iter())
            .chain(&resolved.diagnostics)
            .chain(&checked.diagnostics)
            .map(|d| d.render(&db, mooncake_span::ColorChoice::Never))
            .collect();
        assert!(rendered.is_empty(), "{}", rendered.join("\n"));
    }
}
