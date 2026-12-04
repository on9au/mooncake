//! Building a project: every `.mc` file under the source directory becomes a `.luau` file and
//! its source map under the output directory (DESIGN.md §4.9, §4.10).

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use std::collections::BTreeSet;

use mooncake_luau::{LowerOptions, LuauFile, Unsupported};
use mooncake_span::{Diagnostic, FileId, Severity, SourceDb};
use thiserror::Error;

use crate::project::luau_beside;
use crate::{CompileError, Layout, LayoutError, Project, add_declarations, analyze_project, lower};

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
    /// Rojo's project file can't be read.
    #[error(transparent)]
    Layout(#[from] LayoutError),
}

/// Compiles every `.mc` file of the project, and writes the output unless `options` says only
/// to check. A file with errors writes nothing, and neither does one that imports a module with
/// errors. The Luau that a declaration file describes is copied beside the output.
///
/// # Errors
///
/// Returns an error if the sources or Rojo's project file can't be read, or the output can't be
/// written.
pub fn build(project: &Project, options: BuildOptions) -> Result<BuildReport, BuildError> {
    let src = project.root.join(&project.manifest.build.src);
    if !src.is_dir() {
        return Err(BuildError::MissingSources { path: src });
    }
    let layout = Layout::load(&project.root, &project.manifest.build.out)?;
    let sources = project.source_files().map_err(|source| BuildError::Io {
        action: "read",
        path: src.clone(),
        source,
    })?;

    let mut db = SourceDb::new();
    let decls = add_declarations(&mut db);
    let mut files = Vec::with_capacity(sources.len());
    for rel_src in &sources {
        let path = project.root.join(rel_src);
        let text = fs::read_to_string(&path).map_err(|source| BuildError::Io {
            action: "read",
            path: path.clone(),
            source,
        })?;
        let file = db
            .add(display(rel_src), text)
            .map_err(|err| BuildError::Io {
                action: "read",
                path: path.clone(),
                source: io::Error::other(err),
            })?;
        files.push(project.project_file(&layout, file, rel_src));
    }
    let support_dir = project.support_dir(&layout);
    let support = decls.support_files(support_dir.as_deref().map(|dir| (&layout, dir)));
    files.extend(support.iter().cloned());
    let analysis = analyze_project(&db, &decls, &files);
    // The compiler's own modules that some output requires.
    let mut required: BTreeSet<FileId> = BTreeSet::new();

    let mut report = BuildReport {
        db: SourceDb::new(),
        diagnostics: analysis
            .diagnostics
            .iter()
            .filter(|d| !decls.contains(d.span().file()))
            .cloned()
            .collect(),
        unsupported: Vec::new(),
        files: sources.len(),
        written: Vec::new(),
    };
    for (rel_src, input) in sources.iter().zip(&files) {
        let Some(paths) = project.paths_of(rel_src) else {
            continue;
        };
        if display(rel_src).ends_with(".d.mc") {
            if options.write && input.luau_beside {
                let from = project
                    .root
                    .join(luau_beside(&project.manifest.build.src, &paths.in_src));
                let luau = fs::read_to_string(&from).map_err(|source| BuildError::Io {
                    action: "read",
                    path: from.clone(),
                    source,
                })?;
                write(&project.root.join(&paths.output), &luau)?;
                report.written.push(paths.output.clone());
            }
            continue;
        }
        let luau = match lower(&db, &analysis, input.file, options.lower) {
            Ok(luau) => luau,
            Err(CompileError::Errors) => continue,
            Err(CompileError::Unsupported(unsupported)) => {
                report.unsupported.push(unsupported);
                continue;
            }
        };
        required.extend(
            luau.requires
                .iter()
                .filter(|&&file| support.iter().any(|s| s.file == file)),
        );
        if options.write {
            emit(
                &project.root,
                &luau,
                &paths.output,
                &display(rel_src),
                &mut report,
            )?;
        }
    }
    // The compiler's own modules are written only when used, from their built-in source.
    for file in required {
        let (Some(dir), Some(name)) = (&support_dir, decls.support_name(file)) else {
            continue;
        };
        // The runtime is Luau already.
        if let Some(luau) = decls.support_luau(file) {
            if options.write {
                let output = dir.join(format!("{name}.luau"));
                write(&project.root.join(&output), luau)?;
                report.written.push(output);
            }
            continue;
        }
        let luau = match lower(&db, &analysis, file, options.lower) {
            Ok(luau) => luau,
            Err(CompileError::Errors) => continue,
            Err(CompileError::Unsupported(unsupported)) => {
                report.unsupported.push(unsupported);
                continue;
            }
        };
        if options.write {
            let output = dir.join(format!("{name}.luau"));
            emit(&project.root, &luau, &output, db.name(file), &mut report)?;
        }
    }
    report.db = db;
    Ok(report)
}

/// Writes a file's Luau to `output` and its source map beside it, naming `source` as where it
/// came from.
fn emit(
    root: &Path,
    luau: &LuauFile,
    output: &Path,
    source: &str,
    report: &mut BuildReport,
) -> Result<(), BuildError> {
    let out_name = output
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let map_rel = output.with_file_name(format!("{out_name}.map"));
    let out_dir = output.parent().unwrap_or(Path::new(""));
    let map_source = relative_to(out_dir, Path::new(source));
    let map = luau.source_map.to_json(&out_name, &map_source);
    write(&root.join(output), &luau.code)?;
    write(&root.join(&map_rel), &map)?;
    report.written.push(output.to_path_buf());
    report.written.push(map_rel);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_sources_are_relative_to_the_map() {
        assert_eq!(
            relative_to(Path::new("out/server"), Path::new("src/server/a.mc")),
            "../../src/server/a.mc"
        );
        assert_eq!(relative_to(Path::new(""), Path::new("a.mc")), "a.mc");
    }
}
