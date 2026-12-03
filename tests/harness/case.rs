//! Discovery and parsing of the `.mc` test cases under `tests/cases`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const EXPECT_OUTPUT: &str = "// expect-output:";

/// Which checker the generated Luau has to pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaseKind {
    /// Plain Luau: checked with `luau-analyze` and runnable with `luau`.
    Pure,
    /// Uses the Roblox engine: checked with `luau-lsp` against the Roblox definitions.
    Engine,
}

/// One `.mc` file under `tests/cases`.
#[derive(Debug)]
pub(crate) struct Case {
    /// Path relative to the cases root, such as `lexer/strings.mc`.
    pub(crate) rel_path: PathBuf,
    pub(crate) path: PathBuf,
    pub(crate) source: String,
    pub(crate) kind: CaseKind,
    /// Stdout the generated Luau must print, from the case's `// expect-output:` lines.
    pub(crate) expected_output: Option<String>,
}

impl Case {
    fn new(root: &Path, path: PathBuf, source: String) -> Self {
        let rel_path = path
            .strip_prefix(root)
            .expect("discovered cases are under the cases root")
            .to_path_buf();
        let kind = if rel_path.starts_with("engine") {
            CaseKind::Engine
        } else {
            CaseKind::Pure
        };
        let expected_output = expected_output(&source);
        Self {
            rel_path,
            path,
            source,
            kind,
            expected_output,
        }
    }

    /// The case's relative path with `/` separators, for messages.
    pub(crate) fn name(&self) -> String {
        let parts: Vec<_> = self
            .rel_path
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect();
        parts.join("/")
    }

    /// The file name without the `.mc` extension: `foo.server` for `foo.server.mc`.
    pub(crate) fn stem(&self) -> String {
        let file_name = self
            .rel_path
            .file_name()
            .expect("a case path ends in a file name")
            .to_string_lossy();
        file_name
            .strip_suffix(".mc")
            .unwrap_or(&file_name)
            .to_owned()
    }
}

/// Finds every `.mc` file under `root`, sorted by path.
///
/// A missing `root` counts as having no cases.
pub(crate) fn discover(root: &Path) -> io::Result<Vec<Case>> {
    let mut paths = Vec::new();
    if root.exists() {
        collect_mc_files(root, &mut paths)?;
    }
    paths.sort();
    paths
        .into_iter()
        .map(|path| {
            let source = fs::read_to_string(&path)?;
            Ok(Case::new(root, path, source))
        })
        .collect()
}

fn collect_mc_files(dir: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            // A project is one case of its own (`project.rs`).
            if !path.join(mooncake_driver::MANIFEST_NAME).is_file() {
                collect_mc_files(&path, out)?;
            }
        } else if path.extension().is_some_and(|ext| ext == "mc") {
            out.push(path);
        }
    }
    Ok(())
}

/// Joins the case's `// expect-output:` lines, each one line of expected stdout.
///
/// One space after the colon is dropped, so `// expect-output: hi` expects `hi\n`.
pub(crate) fn expected_output(source: &str) -> Option<String> {
    let lines: Vec<&str> = source
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix(EXPECT_OUTPUT))
        .map(|rest| rest.strip_prefix(' ').unwrap_or(rest))
        .collect();
    if lines.is_empty() {
        return None;
    }
    Some(lines.iter().map(|line| format!("{line}\n")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expected_output_joins_lines_in_order() {
        let source = "\
// expect-output: first
fn main() {}
    // expect-output:  indented
// expect-output:
// expect-output:last";
        assert_eq!(
            expected_output(source).as_deref(),
            Some("first\n indented\n\nlast\n")
        );
    }

    #[test]
    fn no_expect_output_lines_means_no_runtime_check() {
        assert_eq!(expected_output("// expect output: x\nlet x = 1;"), None);
    }

    #[test]
    fn cases_under_engine_are_engine_cases() {
        let root = Path::new("/cases");
        let engine = Case::new(root, root.join("engine/spawn.server.mc"), String::new());
        let pure = Case::new(root, root.join("lexer/engine.mc"), String::new());
        assert_eq!(engine.kind, CaseKind::Engine);
        assert_eq!(engine.name(), "engine/spawn.server.mc");
        assert_eq!(engine.stem(), "spawn.server");
        assert_eq!(pure.kind, CaseKind::Pure);
    }
}
