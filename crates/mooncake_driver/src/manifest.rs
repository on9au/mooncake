//! The project manifest, `mooncake.toml` (DESIGN.md §6.3).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::Context;
use thiserror::Error;

/// The manifest's file name.
pub const MANIFEST_NAME: &str = "mooncake.toml";

/// The contents of `mooncake.toml`. Every section and key is optional.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Manifest {
    /// `[package]`.
    pub package: Package,
    /// `[build]`.
    pub build: Build,
    /// `[contexts]`: which module directories run on the server, the client or both (Q31).
    pub contexts: Contexts,
}

/// `[package]`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Package {
    /// The project's name.
    pub name: Option<String>,
}

/// `[build]`: where sources are read from and output is written to, relative to the manifest.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Build {
    /// The source directory, `src` by default.
    pub src: PathBuf,
    /// The output directory, `out` by default.
    pub out: PathBuf,
    /// Where the compiler's own modules are written, such as `mooncake.datastore`. By default,
    /// a `mooncake` folder in the output directory Rojo puts under `ReplicatedStorage`.
    pub support: Option<PathBuf>,
}

impl Default for Build {
    fn default() -> Self {
        Self {
            src: PathBuf::from("src"),
            out: PathBuf::from("out"),
            support: None,
        }
    }
}

/// `[contexts]`. Script files take their context from their suffix instead.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Contexts {
    /// Directories of server-only modules.
    pub server: Vec<PathBuf>,
    /// Directories of client-only modules.
    pub client: Vec<PathBuf>,
    /// Directories of modules both sides use.
    pub shared: Vec<PathBuf>,
}

impl Contexts {
    /// The context a module at `rel_src`, relative to the project root, is mapped to, by the
    /// directory it's in (Q31). The deepest matching directory wins.
    pub fn context_of(&self, rel_src: &Path) -> Option<Context> {
        [
            (&self.server, Context::Server),
            (&self.client, Context::Client),
            (&self.shared, Context::Shared),
        ]
        .into_iter()
        .flat_map(|(dirs, context)| dirs.iter().map(move |dir| (dir, context)))
        .filter(|(dir, _)| rel_src.starts_with(dir))
        .max_by_key(|(dir, _)| dir.components().count())
        .map(|(_, context)| context)
    }
}

impl Manifest {
    /// Parses a manifest's text.
    ///
    /// # Errors
    ///
    /// Returns the TOML error for malformed text, unknown keys or values of the wrong type.
    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }
}

/// A project: the directory holding `mooncake.toml` and the manifest's settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    /// The project's root, which the manifest's paths are relative to.
    pub root: PathBuf,
    /// The manifest, or the defaults when there's none.
    pub manifest: Manifest,
    /// The manifest file, if one was found.
    pub manifest_path: Option<PathBuf>,
}

/// The manifest couldn't be read.
#[derive(Debug, Error)]
pub enum ProjectError {
    /// Reading the file failed.
    #[error("cannot read {}: {source}", path.display())]
    Read {
        /// The manifest.
        path: PathBuf,
        /// What went wrong.
        source: io::Error,
    },
    /// The file isn't a valid manifest.
    #[error("invalid {}: {source}", path.display())]
    Parse {
        /// The manifest.
        path: PathBuf,
        /// What's wrong with it.
        source: toml::de::Error,
    },
}

impl Project {
    /// Finds the project containing `dir`: the nearest ancestor with a `mooncake.toml`, or
    /// `dir` itself with the default settings when there's none (§6.3).
    ///
    /// # Errors
    ///
    /// Returns an error if a manifest exists but can't be read or parsed.
    pub fn discover(dir: &Path) -> Result<Self, ProjectError> {
        for ancestor in dir.ancestors() {
            let path = ancestor.join(MANIFEST_NAME);
            if !path.is_file() {
                continue;
            }
            let text = fs::read_to_string(&path).map_err(|source| ProjectError::Read {
                path: path.clone(),
                source,
            })?;
            let manifest = Manifest::parse(&text).map_err(|source| ProjectError::Parse {
                path: path.clone(),
                source,
            })?;
            return Ok(Self {
                root: ancestor.to_path_buf(),
                manifest,
                manifest_path: Some(path),
            });
        }
        Ok(Self {
            root: dir.to_path_buf(),
            manifest: Manifest::default(),
            manifest_path: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_is_optional() {
        assert_eq!(Manifest::parse("").unwrap(), Manifest::default());
        assert_eq!(Manifest::default().build.src, PathBuf::from("src"));
    }

    #[test]
    fn parses_the_documented_example() {
        let manifest = Manifest::parse(
            r#"
            [package]
            name = "my-game"

            [build]
            src = "src"
            out = "out"

            [contexts]
            server = ["src/server"]
            client = ["src/client"]
            shared = ["src/shared"]
            "#,
        )
        .unwrap();
        assert_eq!(manifest.package.name.as_deref(), Some("my-game"));
        assert_eq!(manifest.contexts.server, [PathBuf::from("src/server")]);
    }

    #[test]
    fn rejects_unknown_keys() {
        let err = Manifest::parse("[build]\nsrcs = \"src\"\n").unwrap_err();
        assert!(err.to_string().contains("srcs"), "{err}");
    }
}
