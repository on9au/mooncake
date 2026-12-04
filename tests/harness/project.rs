//! Project cases: a directory under `tests/cases` holding a `mooncake.toml` compiles as one
//! project, so its files can import each other (DESIGN.md §3.13).
//!
//! A project case gets one `diagnostics` snapshot and a `luau` snapshot per generated file. The
//! output is checked with luau-lsp under both solvers, through a sourcemap built from the
//! project's layout, and run with `luau` when its scripts have `// expect-output:` lines: each
//! script runs once, in path order, with a small stand-in for `game`, `script` and `require`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use mooncake_driver::{
    CompileError, Declarations, Layout, Location, LowerOptions, MANIFEST_NAME, Project,
};
use mooncake_span::{ColorChoice, Severity, SourceDb};
use serde_json::{Value, json};

use crate::case::expected_output;
use crate::luau::{self, Outcome, Solver};

/// One project under `tests/cases`.
#[derive(Debug)]
pub(crate) struct ProjectCase {
    /// The directory, relative to the cases root.
    pub(crate) rel_dir: PathBuf,
    pub(crate) dir: PathBuf,
}

impl ProjectCase {
    pub(crate) fn name(&self) -> String {
        slash(&self.rel_dir)
    }
}

/// Finds every project directory under `root`, sorted.
pub(crate) fn discover(root: &Path) -> io::Result<Vec<ProjectCase>> {
    let mut dirs = Vec::new();
    if root.exists() {
        collect(root, &mut dirs)?;
    }
    dirs.sort();
    Ok(dirs
        .into_iter()
        .map(|dir| ProjectCase {
            rel_dir: dir
                .strip_prefix(root)
                .expect("discovered projects are under the cases root")
                .to_path_buf(),
            dir,
        })
        .collect())
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    if dir.join(MANIFEST_NAME).is_file() {
        out.push(dir.to_path_buf());
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            collect(&path, out)?;
        }
    }
    Ok(())
}

/// What one project case produced.
pub(crate) struct ProjectOutputs {
    pub(crate) failures: Vec<String>,
    pub(crate) codes: Vec<String>,
}

/// Compiles a project case and checks everything it produced.
pub(crate) fn run(
    case: &ProjectCase,
    db: &mut SourceDb,
    decls: &Declarations,
    snapshot: &dyn Fn(&Path, &str, &str) -> Result<(), String>,
) -> ProjectOutputs {
    let mut failures = Vec::new();
    let project = match Project::discover(&case.dir) {
        Ok(project) => project,
        Err(err) => {
            return ProjectOutputs {
                failures: vec![err.to_string()],
                codes: Vec::new(),
            };
        }
    };
    let layout = match Layout::load(&project.root, &project.manifest.build.out) {
        Ok(layout) => layout,
        Err(err) => {
            return ProjectOutputs {
                failures: vec![err.to_string()],
                codes: Vec::new(),
            };
        }
    };
    let sources = project
        .source_files()
        .unwrap_or_else(|err| panic!("cannot read {}: {err}", case.dir.display()));
    let mut files = Vec::new();
    let mut texts = Vec::new();
    for rel_src in &sources {
        let text = fs::read_to_string(project.root.join(rel_src))
            .unwrap_or_else(|err| panic!("cannot read {}: {err}", rel_src.display()));
        let name = format!("{}/{}", case.name(), slash(rel_src));
        let file = db
            .add(name, text.clone())
            .unwrap_or_else(|err| panic!("{err}"));
        files.push(project.project_file(&layout, file, rel_src));
        texts.push(text);
    }
    // The compiler's own modules, placed as a build places them.
    let support_dir = project.support_dir(&layout);
    let support = decls.support_files(support_dir.as_deref().map(|dir| (&layout, dir)));
    files.extend(support.iter().cloned());
    let db = &*db;
    let analysis = mooncake_driver::analyze_project(db, decls, &files);
    let diagnostics: String = analysis
        .diagnostics
        .iter()
        .map(|d| d.render(db, ColorChoice::Never))
        .collect();
    let codes = analysis
        .diagnostics
        .iter()
        .map(|d| d.code().as_str().to_owned())
        .collect();
    if let Err(failure) = snapshot(&case.rel_dir, "diagnostics", &diagnostics) {
        failures.push(failure);
    }
    let has_errors = analysis
        .diagnostics
        .iter()
        .any(|d| d.severity() == Severity::Error);
    let is_error_case = case.rel_dir.components().any(|c| c.as_os_str() == "errors");
    if is_error_case && !has_errors {
        failures.push("is under `errors/` but produced no error".to_owned());
    }
    if !is_error_case && has_errors {
        failures.push("has errors but isn't under `errors/`".to_owned());
    }

    let scratch = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("harness")
        .join(&case.rel_dir);
    let _ = fs::remove_dir_all(&scratch);
    // (output path relative to the project, location, contents) of every Luau file.
    let mut outputs: Vec<(PathBuf, Option<Location>, String)> = Vec::new();
    let mut scripts: Vec<(PathBuf, Option<Location>, String)> = Vec::new();
    let mut required = BTreeSet::new();
    for ((rel_src, input), text) in sources.iter().zip(&files).zip(&texts) {
        let Some(paths) = project.paths_of(rel_src) else {
            continue;
        };
        if slash(rel_src).ends_with(".d.mc") {
            let beside = project
                .root
                .join(&project.manifest.build.src)
                .join(&paths.in_src)
                .with_file_name(file_name(&paths.output));
            if let Ok(luau) = fs::read_to_string(beside) {
                outputs.push((paths.output.clone(), input.location.clone(), luau));
            }
            continue;
        }
        match mooncake_driver::lower(db, &analysis, input.file, LowerOptions::default()) {
            Ok(luau) => {
                required.extend(luau.requires.iter().copied());
                let name = slash(&paths.in_src);
                let name = name.strip_suffix(".mc").unwrap_or(&name).replace('/', ".");
                if let Err(failure) = snapshot(&case.rel_dir, &format!("{name}.luau"), &luau.code) {
                    failures.push(failure);
                }
                if expected_output(text).is_some() {
                    scripts.push((paths.output.clone(), input.location.clone(), text.clone()));
                }
                outputs.push((paths.output.clone(), input.location.clone(), luau.code));
            }
            Err(CompileError::Errors) => {}
            Err(CompileError::Unsupported(unsupported)) => failures.push(format!(
                "{}: code generation stopped: {unsupported}",
                slash(rel_src)
            )),
        }
    }
    // The compiler's own modules the outputs use, written beside them as a build writes them.
    for input in support
        .iter()
        .filter(|input| required.contains(&input.file))
    {
        let (Some(dir), Some(name)) = (&support_dir, decls.support_name(input.file)) else {
            continue;
        };
        // The runtime is hand-written Luau, checked and run with the outputs but not snapshotted.
        if let Some(luau) = decls.support_luau(input.file) {
            let output = dir.join(format!("{name}.luau"));
            outputs.push((output, input.location.clone(), luau.to_owned()));
            continue;
        }
        match mooncake_driver::lower(db, &analysis, input.file, LowerOptions::default()) {
            Ok(luau) => {
                let snapshot_name = format!("mooncake.{name}.luau");
                if let Err(failure) = snapshot(&case.rel_dir, &snapshot_name, &luau.code) {
                    failures.push(failure);
                }
                let output = dir.join(format!("{name}.luau"));
                outputs.push((output, input.location.clone(), luau.code));
            }
            Err(err) => failures.push(format!("mooncake.{name}: {err}")),
        }
    }
    if outputs.is_empty() {
        return ProjectOutputs { failures, codes };
    }

    for (output, _, code) in &outputs {
        write(&scratch.join(output), code);
    }
    let sourcemap = scratch.join("sourcemap.json");
    write(&sourcemap, &sourcemap_json(&scratch, &outputs));
    for (output, _, _) in &outputs {
        for solver in Solver::BOTH {
            let outcome = luau::analyze_project(&scratch.join(output), &sourcemap, solver);
            if let Outcome::Failed { output: text } = outcome {
                failures.push(format!(
                    "{}: Luau check failed ({solver:?} solver):\n{text}",
                    slash(output)
                ));
            }
        }
    }

    if !scripts.is_empty() {
        let expected: String = scripts
            .iter()
            .filter_map(|(_, _, source)| expected_output(source))
            .collect();
        let bundle = scratch.join("bundle.luau");
        write(&bundle, &bundle_code(&outputs, &scripts));
        match luau::run(&bundle) {
            Outcome::Passed { stdout } if stdout == expected => {}
            Outcome::Passed { stdout } => failures.push(format!(
                "output differs\n--- expected\n{expected}--- actual\n{stdout}"
            )),
            Outcome::Failed { output } => failures.push(format!("runtime error:\n{output}")),
            Outcome::Skipped => {}
        }
    }
    ProjectOutputs { failures, codes }
}

/// A Rojo-style sourcemap of the outputs, for luau-lsp to resolve requires with.
fn sourcemap_json(scratch: &Path, outputs: &[(PathBuf, Option<Location>, String)]) -> String {
    #[derive(Default)]
    struct Node {
        class: Option<&'static str>,
        file: Option<PathBuf>,
        children: BTreeMap<String, Node>,
    }
    fn to_json(name: &str, node: &Node, depth: usize) -> Value {
        let class = node.class.unwrap_or(match depth {
            0 => "DataModel",
            1 => "Folder",
            _ => "Folder",
        });
        // A service's class is its name.
        let class = if depth == 1 && node.class.is_none() {
            name
        } else {
            class
        };
        let mut value = json!({ "name": name, "className": class });
        if let Some(file) = &node.file {
            value["filePaths"] = json!([file.to_string_lossy()]);
        }
        let children: Vec<Value> = node
            .children
            .iter()
            .map(|(child, node)| to_json(child, node, depth + 1))
            .collect();
        if !children.is_empty() {
            value["children"] = Value::Array(children);
        }
        value
    }
    let mut root = Node::default();
    for (output, location, _) in outputs {
        let Some(location) = location else {
            continue;
        };
        let mut node = &mut root;
        for name in &location.path {
            node = node.children.entry(name.clone()).or_default();
        }
        let file = file_name(output);
        node.class = Some(if file.ends_with(".server.luau") {
            "Script"
        } else if file.ends_with(".client.luau") {
            "LocalScript"
        } else {
            "ModuleScript"
        });
        node.file = Some(scratch.join(output));
    }
    to_json("game", &root, 0).to_string()
}

/// One Luau program running every script of `scripts`, in order, with every output available to
/// `require` through stand-ins for `game` and `script`.
fn bundle_code(
    outputs: &[(PathBuf, Option<Location>, String)],
    scripts: &[(PathBuf, Option<Location>, String)],
) -> String {
    let mut code = String::from(BUNDLE_PRELUDE);
    for (_, location, luau) in outputs {
        let Some(location) = location else {
            continue;
        };
        let body = luau
            .lines()
            .map(|line| {
                line.strip_prefix("export type ")
                    .map_or_else(|| line.to_owned(), |rest| format!("type {rest}"))
            })
            .collect::<Vec<_>>()
            .join("\n");
        code.push_str(&format!(
            "__loaders[{:?}] = function(script: any): any\n{body}\nend\n",
            location.path.join("/")
        ));
    }
    for (_, location, _) in scripts {
        if let Some(location) = location {
            let path: Vec<String> = location.path.iter().map(|p| format!("{p:?}")).collect();
            code.push_str(&format!(
                "__loaders[{:?}](__node({{ {} }}))\n",
                location.path.join("/"),
                path.join(", ")
            ));
        }
    }
    code
}

const BUNDLE_PRELUDE: &str = r#"local __loaders: { [string]: (any) -> any } = {}
local __cache: { [string]: any } = {}
local function __node(path: { string }): any
	return setmetatable({ __path = path }, {
		__index = function(_, name: string)
			local next = table.clone(path)
			if name == "Parent" then
				table.remove(next)
			else
				table.insert(next, name)
			end
			return __node(next)
		end,
	})
end
local game = {
	GetService = function(_, name: string): any
		return __node({ name })
	end,
}
local function require(node: any): any
	local key = table.concat(rawget(node, "__path"), "/")
	if __cache[key] == nil then
		local loader = __loaders[key]
		if loader == nil then
			error("no module at " .. key)
		end
		__cache[key] = loader(node)
	end
	return __cache[key]
end
"#;

fn write(path: &Path, contents: &str) {
    let dir = path.parent().expect("a scratch path has a parent");
    fs::create_dir_all(dir).unwrap_or_else(|err| panic!("cannot create {}: {err}", dir.display()));
    fs::write(path, contents)
        .unwrap_or_else(|err| panic!("cannot write {}: {err}", path.display()));
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn slash(path: &Path) -> String {
    path.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}
