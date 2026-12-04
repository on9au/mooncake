//! What a project knows about each of its source files (DESIGN.md §3.13, §4.9): its module path,
//! context, output path and place in the game.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use mooncake_sema::hir::Location;
use mooncake_span::FileId;

use crate::{Context, Layout, Project};

/// One file to analyze, with what its project knows about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectFile {
    /// The file.
    pub file: FileId,
    /// Its module path, such as `["shared", "dice"]`, if it's under the source directory.
    pub module: Option<Vec<String>>,
    /// The context `mooncake.toml` maps it to, for a module.
    pub context: Option<Context>,
    /// Where its Luau ends up in the game.
    pub location: Option<Location>,
    /// For a user declaration file: whether its `.luau` file is beside it.
    pub luau_beside: bool,
    /// Whether it's one of the compiler's own modules ([`crate::SUPPORT`]).
    pub support: bool,
}

impl ProjectFile {
    /// A file outside any project.
    pub fn standalone(file: FileId) -> Self {
        Self {
            file,
            module: None,
            context: None,
            location: None,
            luau_beside: false,
            support: false,
        }
    }
}

/// Where a source file's output goes and what it describes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourcePaths {
    /// The source file, relative to the project root.
    pub source: PathBuf,
    /// The source file, relative to the source directory.
    pub in_src: PathBuf,
    /// The generated Luau (or, for a declaration file, the Luau it describes), relative to the
    /// project root.
    pub output: PathBuf,
}

impl Project {
    /// The output directory of the compiler's own modules: `[build] support`, or else a
    /// `mooncake` folder in the tree Rojo puts under `ReplicatedStorage`.
    pub fn support_dir(&self, layout: &Layout) -> Option<PathBuf> {
        match &self.manifest.build.support {
            Some(dir) => Some(dir.clone()),
            None => layout.shared_dir().map(|dir| dir.join(crate::SUPPORT_ROOT)),
        }
    }

    /// Every `.mc` and `.d.mc` file under the source directory, relative to the project root and
    /// sorted.
    ///
    /// # Errors
    ///
    /// Returns an error if a directory can't be read.
    pub fn source_files(&self) -> io::Result<Vec<PathBuf>> {
        let src = self.root.join(&self.manifest.build.src);
        let mut out = Vec::new();
        collect(&src, &mut out)?;
        let mut files: Vec<PathBuf> = out
            .into_iter()
            .map(|path| {
                path.strip_prefix(&self.root)
                    .map(Path::to_path_buf)
                    .unwrap_or(path)
            })
            .collect();
        files.sort();
        Ok(files)
    }

    /// The paths of a source file given relative to the project root, if it's under the source
    /// directory.
    pub fn paths_of(&self, source: &Path) -> Option<SourcePaths> {
        let in_src = source
            .strip_prefix(&self.manifest.build.src)
            .ok()?
            .to_path_buf();
        let name = in_src.file_name()?.to_string_lossy().into_owned();
        let output = self
            .manifest
            .build
            .out
            .join(&in_src)
            .with_file_name(output_name(&name));
        Some(SourcePaths {
            source: source.to_path_buf(),
            in_src,
            output,
        })
    }

    /// What the project knows about `file`, whose path relative to the project root is
    /// `source`.
    pub fn project_file(&self, layout: &Layout, file: FileId, source: &Path) -> ProjectFile {
        let Some(paths) = self.paths_of(source) else {
            return ProjectFile::standalone(file);
        };
        let declaration = source.to_string_lossy().ends_with(".d.mc");
        let luau_beside = declaration
            && self
                .root
                .join(luau_beside(&self.manifest.build.src, &paths.in_src))
                .is_file();
        ProjectFile {
            file,
            module: module_path(&paths.in_src),
            context: self.manifest.contexts.context_of(source),
            location: layout.location(&paths.output),
            luau_beside,
            support: false,
        }
    }
}

/// The hand-written Luau beside a declaration file (`util.d.mc` → `util.luau`), relative to the
/// project root.
pub(crate) fn luau_beside(src: &Path, in_src: &Path) -> PathBuf {
    let name = in_src
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    src.join(in_src).with_file_name(output_name(&name))
}

/// The output file name of a source file: `crates.server.mc` → `crates.server.luau`, and a
/// declaration file `util.d.mc` → `util.luau`, the file it describes.
pub(crate) fn output_name(name: &str) -> String {
    let stem = name
        .strip_suffix(".d.mc")
        .or_else(|| name.strip_suffix(".mc"))
        .unwrap_or(name);
    format!("{stem}.luau")
}

/// A file's module path (§3.13): its directories and its name without the extensions and script
/// suffix. `init` stands for its directory.
fn module_path(in_src: &Path) -> Option<Vec<String>> {
    let mut parts: Vec<String> = in_src
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let file = parts.pop()?;
    let stem = file
        .strip_suffix(".d.mc")
        .or_else(|| file.strip_suffix(".server.mc"))
        .or_else(|| file.strip_suffix(".client.mc"))
        .or_else(|| file.strip_suffix(".mc"))?;
    if stem != "init" {
        parts.push(stem.to_owned());
    }
    (!parts.is_empty()).then_some(parts)
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            collect(&path, out)?;
        } else if path.extension().is_some_and(|ext| ext == "mc") {
            out.push(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(parts: &[&str]) -> Option<Vec<String>> {
        Some(parts.iter().map(|&p| p.to_owned()).collect())
    }

    #[test]
    fn module_paths_follow_the_source_tree() {
        assert_eq!(
            module_path(Path::new("shared/dice.mc")),
            path(&["shared", "dice"])
        );
        assert_eq!(
            module_path(Path::new("shared/util.d.mc")),
            path(&["shared", "util"])
        );
        assert_eq!(
            module_path(Path::new("server/tower.server.mc")),
            path(&["server", "tower"])
        );
        assert_eq!(module_path(Path::new("shared/init.mc")), path(&["shared"]));
        assert_eq!(module_path(Path::new("init.mc")), None);
    }

    #[test]
    fn output_names_keep_the_script_suffix() {
        assert_eq!(output_name("crates.server.mc"), "crates.server.luau");
        assert_eq!(output_name("shapes.mc"), "shapes.luau");
        assert_eq!(output_name("util.d.mc"), "util.luau");
    }
}
