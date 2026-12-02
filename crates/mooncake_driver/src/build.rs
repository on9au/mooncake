//! Building a project: every `.mc` file under the source directory becomes a `.luau` file and
//! its source map under the output directory (DESIGN.md §4.9, §4.10).

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use mooncake_luau::{LowerOptions, Unsupported};
use mooncake_span::{Diagnostic, Severity, SourceDb, Span};
use thiserror::Error;

use crate::{CompileError, Context, Contexts, Project, add_declarations, compile_in};

/// What a build does besides checking.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BuildOptions {
    /// How the Luau is written.
    pub lower: LowerOptions,
    /// Whether to write the output files; `false` only checks.
    pub write: bool,
}

/// What a build found and wrote.
#[derive(Debug)]
pub struct BuildReport {
    /// Every source file, for rendering diagnostics.
    pub db: SourceDb,
    /// The diagnostics of every file, in file order.
    pub diagnostics: Vec<Diagnostic>,
    /// Uses of features that code generation doesn't support yet.
    pub unsupported: Vec<Unsupported>,
    /// The number of source files.
    pub files: usize,
    /// The files written, relative to the project root.
    pub written: Vec<PathBuf>,
}

impl BuildReport {
    /// Whether the build failed: some file has an error or uses an unsupported feature.
    pub fn failed(&self) -> bool {
        !self.unsupported.is_empty()
            || self
                .diagnostics
                .iter()
                .any(|d| d.severity() == Severity::Error)
    }
}

/// A build couldn't read its sources or write its output.
#[derive(Debug, Error)]
pub enum BuildError {
    /// The source directory doesn't exist.
    #[error("the source directory {} doesn't exist", path.display())]
    MissingSources {
        /// The directory.
        path: PathBuf,
    },
    /// Reading or writing a file failed.
    #[error("cannot {action} {}: {source}", path.display())]
    Io {
        /// "read" or "write".
        action: &'static str,
        /// The file or directory.
        path: PathBuf,
        /// What went wrong.
        source: io::Error,
    },
}

/// Compiles every `.mc` file of the project, and writes the output unless `options` says only
/// to check. A file with errors writes nothing.
///
/// # Errors
///
/// Returns an error if the sources can't be read or the output can't be written.
pub fn build(project: &Project, options: BuildOptions) -> Result<BuildReport, BuildError> {
    let src = project.root.join(&project.manifest.build.src);
    if !src.is_dir() {
        return Err(BuildError::MissingSources { path: src });
    }
    let mut sources = Vec::new();
    collect_sources(&src, &mut sources)?;
    sources.sort();

    let mut db = SourceDb::new();
    let decls = add_declarations(&mut db);
    let mut report = BuildReport {
        db: SourceDb::new(),
        diagnostics: Vec::new(),
        unsupported: Vec::new(),
        files: sources.len(),
        written: Vec::new(),
    };
    for path in sources {
        let rel_src = path
            .strip_prefix(&project.root)
            .unwrap_or(&path)
            .to_path_buf();
        let text = fs::read_to_string(&path).map_err(|source| BuildError::Io {
            action: "read",
            path: path.clone(),
            source,
        })?;
        let file = db
            .add(display(&rel_src), text)
            .map_err(|err| BuildError::Io {
                action: "read",
                path: path.clone(),
                source: io::Error::other(err),
            })?;
        if display(&rel_src).ends_with(".d.mc") {
            report.unsupported.push(Unsupported {
                span: Span::new(file, 0..0),
                what: "declaration files in the source directory",
            });
            continue;
        }
        let context = module_context(&project.manifest.contexts, &rel_src);
        let compiled = compile_in(&db, &decls, file, context, options.lower);
        report.diagnostics.extend(
            compiled
                .analysis
                .diagnostics
                .into_iter()
                .filter(|d| !decls.contains(d.span().file())),
        );
        let luau = match compiled.output {
            Ok(luau) => luau,
            Err(CompileError::Errors) => continue,
            Err(CompileError::Unsupported(unsupported)) => {
                report.unsupported.push(unsupported);
                continue;
            }
        };
        if !options.write {
            continue;
        }
        let rel_in_src = path.strip_prefix(&src).unwrap_or(&path);
        let rel_out = project
            .manifest
            .build
            .out
            .join(rel_in_src)
            .with_file_name(output_name(rel_in_src));
        let out_path = project.root.join(&rel_out);
        let map_path = out_path.with_file_name(format!("{}.map", output_name(rel_in_src)));
        let out_dir = rel_out.parent().unwrap_or(Path::new(""));
        let map_source = relative_to(out_dir, &rel_src);
        let map = luau
            .source_map
            .to_json(&output_name(rel_in_src), &map_source);
        write(&out_path, &luau.code)?;
        write(&map_path, &map)?;
        report.written.push(rel_out.clone());
        report
            .written
            .push(rel_out.with_file_name(format!("{}.map", output_name(rel_in_src))));
    }
    report.db = db;
    Ok(report)
}

fn collect_sources(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), BuildError> {
    let entries = fs::read_dir(dir).map_err(|source| BuildError::Io {
        action: "read",
        path: dir.to_path_buf(),
        source,
    })?;
    for entry in entries {
        let path = entry
            .map_err(|source| BuildError::Io {
                action: "read",
                path: dir.to_path_buf(),
                source,
            })?
            .path();
        if path.is_dir() {
            collect_sources(&path, out)?;
        } else if path.extension().is_some_and(|ext| ext == "mc") {
            out.push(path);
        }
    }
    Ok(())
}

fn write(path: &Path, contents: &str) -> Result<(), BuildError> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|source| BuildError::Io {
            action: "write",
            path: dir.to_path_buf(),
            source,
        })?;
    }
    fs::write(path, contents).map_err(|source| BuildError::Io {
        action: "write",
        path: path.to_path_buf(),
        source,
    })
}

/// `foo.server.luau` for `foo.server.mc`.
fn output_name(source: &Path) -> String {
    let name = source
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    format!("{}.luau", name.strip_suffix(".mc").unwrap_or(&name))
}

/// A path with `/` separators, as diagnostics and source maps show it.
fn display(path: &Path) -> String {
    path.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// The path of `target` as seen from the directory `from`, both relative to the same root.
fn relative_to(from: &Path, target: &Path) -> String {
    if target.is_absolute() {
        return display(target);
    }
    let ups = from
        .components()
        .filter(|c| matches!(c, Component::Normal(_)))
        .count();
    let mut parts: Vec<String> = vec!["..".to_owned(); ups];
    parts.push(display(target));
    parts.join("/")
}

/// The context `[contexts]` maps a source file to, by the directory it's in (Q31). The deepest
/// matching directory wins.
fn module_context(contexts: &Contexts, rel_src: &Path) -> Option<Context> {
    [
        (&contexts.server, Context::Server),
        (&contexts.client, Context::Client),
        (&contexts.shared, Context::Shared),
    ]
    .into_iter()
    .flat_map(|(dirs, context)| dirs.iter().map(move |dir| (dir, context)))
    .filter(|(dir, _)| rel_src.starts_with(dir))
    .max_by_key(|(dir, _)| dir.components().count())
    .map(|(_, context)| context)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_names_keep_the_script_suffix() {
        assert_eq!(
            output_name(Path::new("a/crates.server.mc")),
            "crates.server.luau"
        );
        assert_eq!(output_name(Path::new("shapes.mc")), "shapes.luau");
    }

    #[test]
    fn map_sources_are_relative_to_the_map() {
        assert_eq!(
            relative_to(Path::new("out/server"), Path::new("src/server/a.mc")),
            "../../src/server/a.mc"
        );
        assert_eq!(relative_to(Path::new(""), Path::new("a.mc")), "a.mc");
    }
}
