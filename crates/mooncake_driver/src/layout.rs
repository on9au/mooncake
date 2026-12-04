//! Where output files end up in the game (DESIGN.md §4.9): the `$path`s of Rojo's
//! `default.project.json`, or the layout `rojo init` makes when there's no project file.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use mooncake_sema::hir::Location;
use serde_json::Value;
use thiserror::Error;

/// Rojo's project file, next to `mooncake.toml`.
pub const ROJO_PROJECT_NAME: &str = "default.project.json";

/// The places of a project's files in the game.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    /// Each tree: a path relative to the project root and the instance it becomes, in the
    /// project file's order.
    trees: Vec<(PathBuf, Vec<String>)>,
}

/// The project file couldn't be read.
#[derive(Debug, Error)]
pub enum LayoutError {
    /// Reading the file failed.
    #[error("cannot read {}: {source}", path.display())]
    Read {
        /// The project file.
        path: PathBuf,
        /// What went wrong.
        source: io::Error,
    },
    /// The file isn't JSON.
    #[error("invalid {}: {source}", path.display())]
    Parse {
        /// The project file.
        path: PathBuf,
        /// What's wrong with it.
        source: serde_json::Error,
    },
}

impl Layout {
    /// The layout of the project at `root`: its `default.project.json`, or `rojo init`'s with the
    /// output directory `out` when there's none.
    ///
    /// # Errors
    ///
    /// Returns an error if the project file exists but can't be read or isn't JSON.
    pub fn load(root: &Path, out: &Path) -> Result<Self, LayoutError> {
        let path = root.join(ROJO_PROJECT_NAME);
        if !path.is_file() {
            return Ok(Self::rojo_init(out));
        }
        let text = fs::read_to_string(&path).map_err(|source| LayoutError::Read {
            path: path.clone(),
            source,
        })?;
        Self::parse(&text).map_err(|source| LayoutError::Parse { path, source })
    }

    /// The layout a project file describes.
    ///
    /// # Errors
    ///
    /// Returns the JSON error for malformed text.
    pub fn parse(text: &str) -> Result<Self, serde_json::Error> {
        let project: Value = serde_json::from_str(text)?;
        let mut trees = Vec::new();
        if let Some(tree) = project.get("tree") {
            // Only a place, whose root is the `DataModel`, gives instances absolute paths.
            if tree.get("$className").and_then(Value::as_str) == Some("DataModel") {
                collect(tree, &mut Vec::new(), &mut trees);
            }
        }
        Ok(Self { trees })
    }

    /// The layout `rojo init` makes, for output under `out`.
    pub fn rojo_init(out: &Path) -> Self {
        let tree = |dir: &str, path: &[&str]| {
            (
                normalize(&out.join(dir)),
                path.iter().map(|&s| s.to_owned()).collect(),
            )
        };
        Self {
            trees: vec![
                tree("server", &["ServerScriptService", "Server"]),
                tree(
                    "client",
                    &["StarterPlayer", "StarterPlayerScripts", "Client"],
                ),
                tree("shared", &["ReplicatedStorage", "Shared"]),
            ],
        }
    }

    /// The directory of the first tree Rojo puts under `ReplicatedStorage`, where code both the
    /// server and clients require goes.
    pub fn shared_dir(&self) -> Option<&Path> {
        self.trees
            .iter()
            .find(|(_, instance)| instance.first().is_some_and(|s| s == "ReplicatedStorage"))
            .map(|(dir, _)| dir.as_path())
    }

    /// Where the Luau file at `output`, relative to the project root, ends up: under the deepest
    /// tree containing it. `foo.luau` and `foo.server.luau` become `foo`, and `init.luau` its
    /// folder.
    pub fn location(&self, output: &Path) -> Option<Location> {
        let output = normalize(output);
        let (index, (dir, instance)) = self
            .trees
            .iter()
            .enumerate()
            .filter(|(_, (dir, _))| output.starts_with(dir))
            .max_by_key(|(_, (dir, _))| dir.components().count())?;
        let rest = output.strip_prefix(dir).ok()?;
        let mut path = instance.clone();
        let parts: Vec<String> = rest
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        if let Some((file, dirs)) = parts.split_last() {
            path.extend(dirs.iter().cloned());
            let stem = instance_name(file)?;
            if stem != "init" {
                path.push(stem);
            }
        }
        Some(Location {
            path,
            tree: Some(index),
        })
    }
}

/// Records every `$path` below `node`, whose instance path is `at`.
fn collect(node: &Value, at: &mut Vec<String>, trees: &mut Vec<(PathBuf, Vec<String>)>) {
    let Some(object) = node.as_object() else {
        return;
    };
    let path = match object.get("$path") {
        Some(Value::String(path)) => Some(path.as_str()),
        Some(Value::Object(optional)) => optional.get("optional").and_then(Value::as_str),
        _ => None,
    };
    if let Some(path) = path {
        trees.push((normalize(Path::new(path)), at.clone()));
    }
    for (name, child) in object {
        if name.starts_with('$') {
            continue;
        }
        at.push(name.clone());
        collect(child, at, trees);
        at.pop();
    }
}

/// The instance a Luau file becomes, by Rojo's naming: `foo.luau`, `foo.server.luau` and
/// `foo.client.luau` are `foo`. Other files aren't scripts.
fn instance_name(file: &str) -> Option<String> {
    let stem = file
        .strip_suffix(".luau")
        .or_else(|| file.strip_suffix(".lua"))?;
    let stem = stem
        .strip_suffix(".server")
        .or_else(|| stem.strip_suffix(".client"))
        .unwrap_or(stem);
    Some(stem.to_owned())
}

/// `path` without `.` components or a trailing separator, for prefix comparisons.
fn normalize(path: &Path) -> PathBuf {
    path.components()
        .filter(|c| !matches!(c, Component::CurDir))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn location(layout: &Layout, path: &str) -> Option<Vec<String>> {
        layout.location(Path::new(path)).map(|l| l.path)
    }

    #[test]
    fn rojo_init_places_the_three_directories() {
        let layout = Layout::rojo_init(Path::new("out"));
        assert_eq!(
            location(&layout, "out/shared/dice.luau"),
            Some(vec![
                "ReplicatedStorage".into(),
                "Shared".into(),
                "dice".into()
            ])
        );
        assert_eq!(
            location(&layout, "out/server/tower.server.luau"),
            Some(vec![
                "ServerScriptService".into(),
                "Server".into(),
                "tower".into()
            ])
        );
        assert_eq!(location(&layout, "out/other/x.luau"), None);
    }

    #[test]
    fn project_files_map_paths_and_init_files() {
        let layout = Layout::parse(
            r#"{
                "name": "game",
                "tree": {
                    "$className": "DataModel",
                    "ReplicatedStorage": {
                        "Common": { "$path": "./out/common/" },
                        "Lib": { "$path": { "optional": "out/lib" } }
                    },
                    "ServerScriptService": { "$path": "out/server" }
                }
            }"#,
        )
        .unwrap();
        assert_eq!(
            location(&layout, "out/common/util/init.luau"),
            Some(vec![
                "ReplicatedStorage".into(),
                "Common".into(),
                "util".into()
            ])
        );
        assert_eq!(
            location(&layout, "out/lib/a.luau"),
            Some(vec!["ReplicatedStorage".into(), "Lib".into(), "a".into()])
        );
        assert_eq!(
            location(&layout, "out/server/main.server.luau"),
            Some(vec!["ServerScriptService".into(), "main".into()])
        );
        assert_ne!(
            layout
                .location(Path::new("out/common/a.luau"))
                .unwrap()
                .tree,
            layout
                .location(Path::new("out/server/b.luau"))
                .unwrap()
                .tree
        );
    }

    #[test]
    fn a_model_project_places_nothing() {
        let layout = Layout::parse(r#"{ "name": "lib", "tree": { "$path": "out" } }"#).unwrap();
        assert_eq!(location(&layout, "out/a.luau"), None);
    }
}
