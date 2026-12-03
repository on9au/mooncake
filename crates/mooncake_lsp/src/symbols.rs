//! The document outline, read from the syntax tree so it works on code with errors.

use mooncake_span::{FileId, Span};
use mooncake_syntax::{SyntaxKind, SyntaxNode};

use crate::world::World;

/// What a symbol in the outline is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SymbolKind {
    Function,
    Method,
    Class,
    Interface,
    Impl,
    Field,
    Variable,
    Namespace,
    Constructor,
    Operator,
}

/// One entry of the outline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub kind: SymbolKind,
    /// The whole declaration.
    pub span: Span,
    /// The name, or the header of an impl block.
    pub name_span: Span,
    pub children: Vec<Symbol>,
}

impl World {
    /// The outline of `file`: its items and their members.
    pub fn symbols(&self, file: FileId) -> Vec<Symbol> {
        let Some(ctx) = self.ctx(file) else {
            return Vec::new();
        };
        let Some(parse) = ctx.parse_of(file) else {
            return Vec::new();
        };
        symbols_in(&parse.syntax(), file, None)
    }
}

fn symbols_in(node: &SyntaxNode, file: FileId, container: Option<SyntaxKind>) -> Vec<Symbol> {
    let mut out = Vec::new();
    for child in node.children() {
        let kind = child.kind();
        match symbol_kind(kind, container) {
            Some(symbol_kind) => {
                if let Some(symbol) = symbol(&child, file, symbol_kind) {
                    out.push(symbol);
                }
            }
            // Members sit inside bodies and blocks of these.
            None if matches!(
                kind,
                SyntaxKind::ClassBody | SyntaxKind::CtorParamList | SyntaxKind::Block
            ) && container.is_some() =>
            {
                out.extend(symbols_in(&child, file, container));
            }
            None => {}
        }
    }
    out
}

fn symbol_kind(kind: SyntaxKind, container: Option<SyntaxKind>) -> Option<SymbolKind> {
    use SyntaxKind::*;
    let member = matches!(
        container,
        Some(ImplBlock | InterfaceDecl | ExternClass | ClassDecl)
    );
    Some(match kind {
        FnDecl | ExternFn if member => SymbolKind::Method,
        FnDecl | ExternFn => SymbolKind::Function,
        ClassDecl | ExternClass => SymbolKind::Class,
        InterfaceDecl => SymbolKind::Interface,
        ImplBlock => SymbolKind::Impl,
        FieldDecl => SymbolKind::Field,
        CtorParam => SymbolKind::Field,
        ExternLet if member => SymbolKind::Field,
        ExternLet => SymbolKind::Variable,
        // Only a script's top-level `let`s; a function's locals aren't in the outline.
        LetStmt if container.is_none() => SymbolKind::Variable,
        ExternNamespace => SymbolKind::Namespace,
        ExternConstructor => SymbolKind::Constructor,
        ExternOperator => SymbolKind::Operator,
        _ => return None,
    })
}

fn symbol(node: &SyntaxNode, file: FileId, kind: SymbolKind) -> Option<Symbol> {
    let span = span_of(node, file);
    let (name, name_span) = match kind {
        SymbolKind::Impl => {
            // `impl Shape for Circle`, up to the `{`.
            let header_end = node
                .children_with_tokens()
                .find(|el| el.kind() == SyntaxKind::LBrace)
                .map_or(node.text_range().end(), |brace| brace.text_range().start());
            let start = node.text_range().start();
            let text = node.text().slice(..header_end - start).to_string();
            let name = text.split_whitespace().collect::<Vec<_>>().join(" ");
            let name_span = Span::new(file, u32::from(start)..u32::from(header_end));
            (name, name_span)
        }
        SymbolKind::Constructor => ("constructor".to_owned(), span),
        SymbolKind::Operator => {
            let op = node
                .children_with_tokens()
                .filter_map(|el| el.into_token())
                .find(|t| !t.kind().is_trivia() && t.kind() != SyntaxKind::OperatorKw)
                .map(|t| t.text().to_owned())
                .unwrap_or_default();
            (format!("operator {op}"), span)
        }
        _ => {
            let name = node.children().find(|c| c.kind() == SyntaxKind::Name)?;
            let text = name.text().to_string();
            if text.is_empty() {
                return None;
            }
            (text, span_of(&name, file))
        }
    };
    // `class P(x: Int)`: only `let` constructor parameters are fields.
    if node.kind() == SyntaxKind::CtorParam
        && !node
            .children_with_tokens()
            .any(|el| el.kind() == SyntaxKind::LetKw)
    {
        return None;
    }
    let children = match kind {
        SymbolKind::Class | SymbolKind::Interface | SymbolKind::Impl | SymbolKind::Namespace => {
            symbols_in(node, file, Some(node.kind()))
        }
        _ => Vec::new(),
    };
    Some(Symbol {
        name,
        kind,
        span,
        name_span,
        children,
    })
}

fn span_of(node: &SyntaxNode, file: FileId) -> Span {
    let range = node.text_range();
    Span::new(file, u32::from(range.start())..u32::from(range.end()))
}
