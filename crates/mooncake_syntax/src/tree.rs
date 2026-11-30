//! The lossless syntax tree (Q22), built on rowan.

use mooncake_span::{Diagnostic, FileId};
use rowan::GreenNode;

use crate::SyntaxKind;

/// Tags rowan trees with mooncake's [`SyntaxKind`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Mooncake {}

impl rowan::Language for Mooncake {
    type Kind = SyntaxKind;

    fn kind_from_raw(raw: rowan::SyntaxKind) -> SyntaxKind {
        SyntaxKind::from_raw(raw.0)
    }

    fn kind_to_raw(kind: SyntaxKind) -> rowan::SyntaxKind {
        rowan::SyntaxKind(kind as u16)
    }
}

/// A node of a mooncake syntax tree.
pub type SyntaxNode = rowan::SyntaxNode<Mooncake>;
/// A token of a mooncake syntax tree.
pub type SyntaxToken = rowan::SyntaxToken<Mooncake>;
/// A node or token of a mooncake syntax tree.
pub type SyntaxElement = rowan::SyntaxElement<Mooncake>;

/// Which grammar a file follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileKind {
    /// A `.mc` module or script: items, plus statements at the top level.
    Source,
    /// A `.d.mc` declaration file: only `extern` declarations.
    Declaration,
}

impl FileKind {
    /// Picks the grammar from a file name: `.d.mc` files are declarations.
    pub fn from_file_name(name: &str) -> Self {
        if name.ends_with(".d.mc") {
            Self::Declaration
        } else {
            Self::Source
        }
    }
}

/// The result of parsing one file.
#[derive(Debug, Clone)]
pub struct Parse {
    green: GreenNode,
    file: FileId,
    diagnostics: Vec<Diagnostic>,
}

impl Parse {
    pub(crate) fn new(green: GreenNode, file: FileId, diagnostics: Vec<Diagnostic>) -> Self {
        Self {
            green,
            file,
            diagnostics,
        }
    }

    /// Returns the root `SourceFile` node. Its text is exactly the file's text.
    pub fn syntax(&self) -> SyntaxNode {
        SyntaxNode::new_root(self.green.clone())
    }

    /// Returns the file that was parsed.
    pub fn file(&self) -> FileId {
        self.file
    }

    /// Returns the lexer and parser diagnostics, ordered by position.
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }
}

/// Renders a tree with one node or token per line, indented by depth, for snapshot tests.
pub fn dump_tree(node: &SyntaxNode) -> String {
    format!("{node:#?}")
}
