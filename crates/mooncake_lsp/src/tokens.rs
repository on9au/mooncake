//! Semantic tokens: highlighting from the real token kinds and what each name refers to.

use mooncake_sema::hir::{DefKind, LocalKind};
use mooncake_span::{FileId, Span};
use mooncake_syntax::SyntaxKind;

use crate::index::Target;
use crate::world::{Ctx, World};

/// What a highlighted token is. The order is the legend the server announces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenType {
    Namespace,
    Type,
    Class,
    Enum,
    Interface,
    TypeParameter,
    Parameter,
    Variable,
    Property,
    EnumMember,
    Function,
    Method,
    Keyword,
    Comment,
    String,
    Number,
    Operator,
    Decorator,
}

impl TokenType {
    /// Every type, in legend order.
    pub const ALL: [TokenType; 18] = [
        Self::Namespace,
        Self::Type,
        Self::Class,
        Self::Enum,
        Self::Interface,
        Self::TypeParameter,
        Self::Parameter,
        Self::Variable,
        Self::Property,
        Self::EnumMember,
        Self::Function,
        Self::Method,
        Self::Keyword,
        Self::Comment,
        Self::String,
        Self::Number,
        Self::Operator,
        Self::Decorator,
    ];

    /// The LSP name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Namespace => "namespace",
            Self::Type => "type",
            Self::Class => "class",
            Self::Enum => "enum",
            Self::Interface => "interface",
            Self::TypeParameter => "typeParameter",
            Self::Parameter => "parameter",
            Self::Variable => "variable",
            Self::Property => "property",
            Self::EnumMember => "enumMember",
            Self::Function => "function",
            Self::Method => "method",
            Self::Keyword => "keyword",
            Self::Comment => "comment",
            Self::String => "string",
            Self::Number => "number",
            Self::Operator => "operator",
            Self::Decorator => "decorator",
        }
    }
}

/// Token modifiers, as bits in legend order.
pub mod modifier {
    /// Where the name is declared.
    pub const DECLARATION: u32 = 1 << 0;
    /// A `static` member.
    pub const STATIC: u32 = 1 << 1;
    /// Marked `@deprecated`.
    pub const DEPRECATED: u32 = 1 << 2;
    /// From a built-in declaration file.
    pub const DEFAULT_LIBRARY: u32 = 1 << 3;
    /// A doc comment.
    pub const DOCUMENTATION: u32 = 1 << 4;
    /// A `let mut` local or field.
    pub const MUTABLE: u32 = 1 << 5;

    /// The LSP names, in bit order.
    pub const NAMES: [&str; 6] = [
        "declaration",
        "static",
        "deprecated",
        "defaultLibrary",
        "documentation",
        "mutable",
    ];
}

/// One highlighted token. It never spans lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SemanticToken {
    pub span: Span,
    pub ty: TokenType,
    /// [`modifier`] bits.
    pub modifiers: u32,
}

impl World {
    /// The highlighted tokens of `file`, in order.
    pub fn semantic_tokens(&self, file: FileId) -> Vec<SemanticToken> {
        let Some(ctx) = self.ctx(file) else {
            return Vec::new();
        };
        let text = ctx.text();
        let Some(parse) = ctx.parse_of(ctx.fa.file) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for token in parse
            .syntax()
            .descendants_with_tokens()
            .filter_map(|el| el.into_token())
        {
            let range = token.text_range();
            let span = Span::new(file, u32::from(range.start())..u32::from(range.end()));
            let Some((ty, modifiers)) = ctx.classify(token.kind(), span, token.parent()) else {
                continue;
            };
            // Split multi-line tokens (block comments, strings) at line breaks.
            let mut start = span.start();
            for line in text[span.range()].split_inclusive('\n') {
                let len = u32::try_from(line.trim_end_matches(['\n', '\r']).len())
                    .expect("spans fit in u32");
                if len > 0 {
                    out.push(SemanticToken {
                        span: Span::new(file, start..start + len),
                        ty,
                        modifiers,
                    });
                }
                start += u32::try_from(line.len()).expect("spans fit in u32");
            }
        }
        out
    }
}

impl Ctx<'_> {
    fn classify(
        &self,
        kind: SyntaxKind,
        span: Span,
        parent: Option<mooncake_syntax::SyntaxNode>,
    ) -> Option<(TokenType, u32)> {
        use SyntaxKind::*;
        let parent_kind = parent.map(|p| p.kind());
        let ty = match kind {
            Ident => return self.classify_name(span, parent_kind),
            LineComment | BlockComment => TokenType::Comment,
            DocComment => return Some((TokenType::Comment, modifier::DOCUMENTATION)),
            Int | Number => TokenType::Number,
            StrStart | StrText | Escape | StrEnd => TokenType::String,
            InterpStart | InterpEnd | Dollar => TokenType::Operator,
            At => TokenType::Decorator,
            QuestionDot | QuestionColon | Question | Arrow | FatArrow | DotDot | DotDotEq
            | Bang | Eq | EqEq | BangEq | LtEq | GtEq | Plus | Minus | Star | Slash | Percent
            | PlusEq | MinusEq | StarEq | SlashEq | PercentEq | AmpAmp | PipePipe | Pipe => {
                TokenType::Operator
            }
            Lt | Gt if parent_kind == Some(BinExpr) => TokenType::Operator,
            _ if kind.is_keyword() => TokenType::Keyword,
            _ => return None,
        };
        Some((ty, 0))
    }

    fn classify_name(&self, span: Span, parent: Option<SyntaxKind>) -> Option<(TokenType, u32)> {
        if parent == Some(SyntaxKind::Attr) {
            return Some((TokenType::Decorator, 0));
        }
        let occurrence = self.fa.index.exact(span)?;
        let mut modifiers = if occurrence.decl {
            modifier::DECLARATION
        } else {
            0
        };
        let ty = match occurrence.target {
            Target::Local(body, local) => {
                let local = self.hir().body(body).local(local);
                if local.mutable {
                    modifiers |= modifier::MUTABLE;
                }
                match local.kind {
                    LocalKind::Param | LocalKind::CtorParam | LocalKind::LambdaParam => {
                        TokenType::Parameter
                    }
                    LocalKind::Let | LocalKind::For => TokenType::Variable,
                }
            }
            Target::Def(def) => {
                let hir = self.hir();
                let d = hir.def(def);
                if self.decls.contains(d.span.file()) {
                    modifiers |= modifier::DEFAULT_LIBRARY;
                }
                let parent_kind = d.parent.map(|p| &hir.def(p).kind);
                let in_enum = d.parent.is_some_and(|p| {
                    hir.def(p)
                        .parent
                        .is_some_and(|ns| hir.def(ns).name == "Enum")
                });
                let attrs = match &d.kind {
                    DefKind::Fn(f) => &f.attrs[..],
                    DefKind::Class(c) => &c.attrs[..],
                    DefKind::Field(f) => &f.attrs[..],
                    DefKind::Global(g) => &g.attrs[..],
                    _ => &[],
                };
                if attrs.iter().any(|a| a.name == "deprecated") {
                    modifiers |= modifier::DEPRECATED;
                }
                match &d.kind {
                    DefKind::Fn(_) => {
                        let member = matches!(
                            parent_kind,
                            Some(DefKind::Impl(_) | DefKind::Class(_) | DefKind::Interface(_))
                        );
                        if crate::describe::is_method(hir, def) {
                            TokenType::Method
                        } else {
                            if member {
                                modifiers |= modifier::STATIC;
                            }
                            TokenType::Function
                        }
                    }
                    DefKind::Class(_) => {
                        let enum_class = parent_kind
                            .is_some_and(|_| d.parent.is_some_and(|p| hir.def(p).name == "Enum"));
                        if enum_class {
                            TokenType::Enum
                        } else {
                            TokenType::Class
                        }
                    }
                    DefKind::Interface(_) => TokenType::Interface,
                    DefKind::Field(f) => {
                        if in_enum && f.is_static {
                            TokenType::EnumMember
                        } else {
                            if f.is_static {
                                modifiers |= modifier::STATIC;
                            }
                            if f.mutable {
                                modifiers |= modifier::MUTABLE;
                            }
                            TokenType::Property
                        }
                    }
                    DefKind::Global(g) => {
                        if g.mutable {
                            modifiers |= modifier::MUTABLE;
                        }
                        TokenType::Variable
                    }
                    DefKind::Namespace(_) => TokenType::Namespace,
                    DefKind::TypeParam { .. } => TokenType::TypeParameter,
                    DefKind::Constructor(_) => TokenType::Function,
                    DefKind::Operator(_) => TokenType::Operator,
                    DefKind::Impl(_) => return None,
                }
            }
        };
        Some((ty, modifiers))
    }
}
